//! 3-D Secure SolCard: jedna runda od wyboru kanału do nowej wiadomości, bez odczytu kodu i ponawiania kliknięć.

use std::thread;
use std::time::{Duration, Instant};

use jarvo_rdzen::zmiany_hosta::casefold;
use serde_json::{Map, Value};

use super::klient::Klient;
use super::migawka::{opis_migawki, zapamietaj_migawke};
use super::stale::*;

fn wiadomosci(sc: &Map<String, Value>) -> Vec<Value> {
    let mut wynik: Vec<Value> = Vec::new();
    let Some(Value::Array(elementy)) = sc.get("elements") else {
        return wynik;
    };
    for e in elementy {
        let Some(em) = e.as_object() else {
            continue;
        };
        let rola = em.get("role").and_then(Value::as_str).unwrap_or("");
        if rola != "table row" {
            continue;
        }
        let label = tekst_py(em.get("label"));
        let zlozone = casefold(&label);
        if zlozone.contains("transaction confirmation") && zlozone.contains("solcard") {
            wynik.push(e.clone());
        }
    }
    wynik
}

fn gmail_inbox(m: &Map<String, Value>) -> bool {
    let url = m.get("url").and_then(Value::as_str).unwrap_or("");
    if !url.starts_with(GMAIL) {
        return false;
    }
    let po_hash = url.split_once('#').map_or("", |(_, b)| b);
    po_hash == "inbox"
}

fn stan(c: &Klient, nr: &Value, koniec: Instant) -> Result<Map<String, Value>, BladW> {
    let czas = koniec
        .saturating_duration_since(Instant::now())
        .as_secs_f64()
        .max(1.0);
    let mut args = Map::new();
    args.insert("window_id".to_owned(), nr.clone());
    args.insert("include_screenshot".to_owned(), Value::Bool(false));
    let w = c.narzedzie("get_window_state", &Value::Object(args), czas)?;
    if w.get("isError").is_some_and(prawda) {
        return Ok(Map::new());
    }
    match w.get("structuredContent") {
        Some(Value::Object(m)) => {
            let v = Value::Object(m.clone());
            if prawda(&v) {
                Ok(m.clone())
            } else {
                Ok(Map::new())
            }
        }
        _ => Ok(Map::new()),
    }
}

pub(crate) fn autoryzacja(
    c: &Klient,
    okno: Option<&Value>,
    po_kliku: bool,
) -> Result<String, BladW> {
    let koniec = Instant::now() + Duration::from_secs_f64(CZAS_AUTORYZACJA);
    let okno_ok = okno.is_some_and(prawda);
    let mut bank = if okno_ok {
        stan(c, okno.unwrap(), koniec)?
    } else {
        Map::new()
    };
    if po_kliku {
        let do_wyboru = std::cmp::min(koniec, Instant::now() + Duration::from_secs(15));
        while !bank.is_empty() && Instant::now() < do_wyboru {
            let gmail_ok = bank.get("gmail_3ds").is_some_and(prawda);
            let mut przerwij = false;
            if gmail_ok {
                if let Some(Value::Array(elementy)) = bank.get("elements") {
                    for e in elementy {
                        let Some(em) = e.as_object() else {
                            continue;
                        };
                        let rola = em.get("role").and_then(Value::as_str).unwrap_or("");
                        if matches!(
                            rola,
                            "entry" | "password text" | "radio button" | "label"
                        ) && em.get("element_index").is_some_and(prawda)
                        {
                            przerwij = true;
                            break;
                        }
                    }
                }
            }
            if przerwij {
                break;
            }
            let dialog = bank.get("dialog").is_some_and(prawda);
            let warning = bank.get("warning").is_some_and(prawda);
            if dialog || (warning && !gmail_ok) {
                break;
            }
            thread::sleep(Duration::from_millis(500));
            bank = if okno_ok {
                stan(c, okno.unwrap(), koniec)?
            } else {
                Map::new()
            };
        }
        if !bank.get("gmail_3ds").is_some_and(prawda) {
            return Ok(
                "Nie wykryto wyboru 3D Secure. Sprawdź wynik w sklepie i u wydawcy, nie ponawiaj płatności."
                    .to_owned(),
            );
        }
    }
    let gmail_val = bank
        .get("gmail_3ds")
        .cloned()
        .unwrap_or(Value::Null);
    if !prawda(&gmail_val) {
        return Ok(
            "Brak aktywnego wyboru 3D Secure z przygotowaną pocztą. Sprawdź stan banku, nie ponawiaj płatności."
                .to_owned(),
        );
    }
    let okno_val = okno.unwrap_or(&Value::Null);
    let bank_win = bank.get("window_id").unwrap_or(&Value::Null);
    if !rowne_py(bank_win, okno_val) {
        return Ok(
            "Brak aktywnego wyboru 3D Secure z przygotowaną pocztą. Sprawdź stan banku, nie ponawiaj płatności."
                .to_owned(),
        );
    }
    let elementy: Vec<Value> = bank
        .get("elements")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut email: Vec<Value> = Vec::new();
    let mut dalej: Vec<Value> = Vec::new();
    for e in &elementy {
        let Some(em) = e.as_object() else {
            continue;
        };
        let rola = em.get("role").and_then(Value::as_str).unwrap_or("");
        if matches!(rola, "label" | "radio button") {
            let label = tekst_py(em.get("label"));
            if email_3ds(&label) {
                email.push(e.clone());
            }
        }
        if matches!(rola, "link" | "push button") {
            if em
                .get("label")
                .is_some_and(|v| rowne_py(v, &Value::String("Next".to_owned())))
            {
                dalej.push(e.clone());
            }
        }
    }
    if email.len() != 1 || dalej.len() != 1 {
        let bank_v = Value::Object(bank.clone());
        zapamietaj_migawke(c, &bank_v)?;
        let opis = opis_migawki(&bank_v)?;
        return Ok(format!(
            "Nie wysłano ponownie kodu. Stan banku:\n{}",
            opis.join("\n")
        ));
    }
    let poczta = stan(c, &gmail_val, koniec)?;
    if !gmail_inbox(&poczta) {
        let gmail_txt = tekst_py(Some(&gmail_val));
        return Ok(format!(
            "Przed wysłaniem kodu otwórz Odebrane w oknie {gmail_txt}. Nie kliknięto Next."
        ));
    }
    let stare: Vec<Value> = wiadomosci(&poczta)
        .iter()
        .filter_map(|e| e.as_object().and_then(|m| m.get("label")).cloned())
        .collect();
    let checked = email[0]
        .as_object()
        .and_then(|m| m.get("states"))
        .is_some_and(|s| zawiera_wartosc(s, "checked"));
    let cele: Vec<Value> = if checked {
        dalej.clone()
    } else {
        let mut wszystkie = email.clone();
        wszystkie.extend(dalej.clone());
        wszystkie
    };
    let mut steps: Vec<Value> = Vec::new();
    for e in &cele {
        let mut click = Map::new();
        click.insert(
            "element_index".to_owned(),
            e.as_object()
                .and_then(|m| m.get("element_index"))
                .cloned()
                .unwrap_or(Value::Null),
        );
        let mut krok = Map::new();
        krok.insert("click".to_owned(), Value::Object(click));
        steps.push(Value::Object(krok));
    }
    let mut args = Map::new();
    args.insert("window_id".to_owned(), (*okno_val).clone());
    args.insert(
        "snapshot_id".to_owned(),
        bank.get("snapshot_id").cloned().unwrap_or(Value::Null),
    );
    args.insert("steps".to_owned(), Value::Array(steps));
    let czas = koniec
        .saturating_duration_since(Instant::now())
        .as_secs_f64()
        .max(1.0);
    let w = c.narzedzie("run_steps", &Value::Object(args), czas)?;
    if w.get("isError").is_some_and(prawda) {
        return Ok(blad_wynik(&w));
    }
    zapamietaj_migawke(c, &Value::Object(bank.clone()))?;
    while Instant::now() < koniec {
        let poczta = stan(c, &gmail_val, koniec)?;
        if !gmail_inbox(&poczta) {
            break;
        }
        let nowe: Vec<Value> = wiadomosci(&poczta)
            .into_iter()
            .filter(|e| {
                let label = e
                    .as_object()
                    .and_then(|m| m.get("label"))
                    .cloned()
                    .unwrap_or(Value::Null);
                !stare.iter().any(|s| rowne_py(s, &label))
            })
            .collect();
        if nowe.len() > 1 {
            break;
        }
        if let Some(nowe_pierwsze) = nowe.first() {
            let bank2 = if okno_ok {
                stan(c, okno.unwrap(), koniec)?
            } else {
                Map::new()
            };
            let gmail_bank = bank2.get("gmail_3ds").cloned().unwrap_or(Value::Null);
            if !rowne_py(&gmail_bank, &gmail_val) {
                break;
            }
            zapamietaj_migawke(c, &Value::Object(bank2.clone()))?;
            let elems = bank2
                .get("elements")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut pola_linie: Vec<String> = Vec::new();
            for e in &elems {
                let Some(em) = e.as_object() else {
                    continue;
                };
                let rola = em.get("role").and_then(Value::as_str).unwrap_or("");
                if !matches!(rola, "entry" | "password text" | "push button" | "link") {
                    continue;
                }
                if !em.get("element_index").is_some_and(prawda) {
                    continue;
                }
                if em
                    .get("states")
                    .is_some_and(|s| zawiera_wartosc(s, "offscreen"))
                {
                    continue;
                }
                let label = tekst_or_pusty(em.get("label"));
                let token = tekst_py(em.get("element_token"));
                pola_linie.push(format!("{rola} {label}: element_token={token}"));
            }
            let pola = pola_linie.join("\n");
            let token0 = tekst_py(
                nowe_pierwsze
                    .as_object()
                    .and_then(|m| m.get("element_token")),
            );
            let gmail_txt = tekst_py(Some(&gmail_val));
            let okno_txt = tekst_py(okno);
            return Ok(format!(
                "Nowa wiadomość SolCard w Gmail, okno {gmail_txt}, element_token={token0}. Otwórz ją przez kroki z obserwuj=true. Sprawdź sprzedawcę, kwotę i czas. Bank: okno {okno_txt}, użyj element_token w jednej paczce po potwierdzeniu zgodności. Nie klikaj Zapłać ani nie wysyłaj kodu ponownie.\n{pola}"
            ));
        }
        thread::sleep(Duration::from_secs(1));
    }
    let gmail_txt = tekst_py(Some(&gmail_val));
    let okno_txt = tekst_py(okno);
    Ok(format!(
        "Wybrano e-mail. Nie potwierdzono jednej nowej wiadomości i aktywnego formularza. Sprawdź okna {gmail_txt} i {okno_txt} przez patrz. Nie ponawiaj płatności ani wysyłki kodu."
    ))
}
