//! Akcje stron wtyczki: `idz`, `patrz`, `kroki`, `czekaj`, `odtworz` i `autoryzacja`.

use serde_json::{Map, Value};

use super::autoryzacja::autoryzacja;
use super::klient::Klient;
use super::migawka::{maks, opis_migawki, zapamietaj_migawke};
use super::sciezki;
use super::stale::*;

pub(crate) fn strona(
    akcja: &str,
    args: &Value,
    c: &Klient,
    env: &super::ekran::Env,
) -> Result<String, BladW> {
    let okno = args.get("okno").and_then(int_not_bool);
    let mut cel = Map::new();
    if let Some(n) = okno {
        cel.insert("window_id".to_owned(), Value::from(n));
    }
    match akcja {
        "autoryzacja" => {
            let okno_val = okno.map(Value::from);
            autoryzacja(c, okno_val.as_ref(), false)
        }
        "patrz" => {
            let mut a = cel.clone();
            a.insert("include_screenshot".to_owned(), Value::Bool(false));
            a.insert("max_elements".to_owned(), Value::from(maks(args)));
            let w = c.narzedzie("get_window_state", &Value::Object(a), CZAS_PATRZ)?;
            let sc: Map<String, Value> = match w.get("structuredContent") {
                Some(Value::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            if w.get("isError").is_some_and(prawda)
                || !sc.get("snapshot_id").is_some_and(prawda)
            {
                return Ok(blad_wynik(&w));
            }
            let sc_v = Value::Object(sc);
            zapamietaj_migawke(c, &sc_v)?;
            Ok(opis_migawki(&sc_v)?.join("\n"))
        }
        "idz" => {
            let adres = jarvo_rdzen::system::py_strip(&tekst_or_pusty(args.get("adres")))
                .to_owned();
            if adres.is_empty() {
                return Ok(
                    "BŁĄD adres: podaj `adres` (pełny adres http:// albo https://)".to_owned()
                );
            }
            let mut a = cel.clone();
            a.insert("url".to_owned(), Value::String(adres.clone()));
            let w = c.narzedzie("navigate", &Value::Object(a), CZAS_IDZ)?;
            if w.get("isError").is_some_and(prawda) {
                return Ok(blad_wynik(&w));
            }
            let sc: Map<String, Value> = match w.get("structuredContent") {
                Some(Value::Object(m)) if !m.is_empty() => m.clone(),
                _ => Map::new(),
            };
            let url_po = tekst_or_pusty(sc.get("url"));
            let mut nav = Map::new();
            nav.insert("url".to_owned(), Value::String(adres.clone()));
            let mut krok = Map::new();
            krok.insert("navigate".to_owned(), Value::Object(nav));
            sciezki::nagraj_krok(c, &Value::Object(krok), None, &url_po);
            let nowy_adres = if !url_po.is_empty() {
                url_po.clone()
            } else {
                adres.clone()
            };
            c.dane.lock().unwrap_or_else(|e| e.into_inner()).adres = nowy_adres;
            let okno_txt = match sc.get("window_id") {
                Some(v) => tekst_py(Some(v)),
                None => match okno {
                    Some(n) if n != 0 => n.to_string(),
                    _ => String::new(),
                },
            };
            let tytul = tekst_or_pusty(sc.get("title"));
            let url = tekst_or_pusty(sc.get("url"));
            let wiadomosc = if sc.get("message").is_some_and(prawda) {
                tekst_py(sc.get("message"))
            } else {
                tekst_wyniku(&w)
            };
            Ok(format!(
                "ok: okno {okno_txt} „{tytul}” {url}\n{wiadomosc}"
            ))
        }
        "czekaj" => {
            let mut a = cel.clone();
            if args.get("tekst").is_some_and(prawda) {
                a.insert("text".to_owned(), Value::String(tekst_py(args.get("tekst"))));
                if matches!(args.get("zniknie"), Some(Value::Bool(true))) {
                    a.insert("gone".to_owned(), Value::Bool(true));
                }
            } else if args.get("adres").is_some_and(prawda) {
                a.insert(
                    "url".to_owned(),
                    Value::String(tekst_py(args.get("adres"))),
                );
            }
            if let Some(v) = args.get("sekundy") {
                if !matches!(v, Value::Bool(_)) {
                    if let Some(f) = v.as_f64() {
                        if f >= 0.0 {
                            let ms = (f.min(30.0) * 1000.0).trunc() as i64;
                            a.insert("timeout_ms".to_owned(), Value::from(ms));
                        }
                    }
                }
            }
            let w = c.narzedzie("wait_for", &Value::Object(a.clone()), CZAS_CZEKAJ)?;
            if w.get("isError").is_some_and(prawda) {
                return Ok(blad_wynik(&w));
            }
            let mut bez_okna = Map::new();
            for (k, v) in &a {
                if k != "window_id" {
                    bez_okna.insert(k.clone(), v.clone());
                }
            }
            let mut krok = Map::new();
            krok.insert("wait_for".to_owned(), Value::Object(bez_okna));
            sciezki::nagraj_krok(c, &Value::Object(krok), None, "");
            Ok(format!("ok: {}", tekst_wyniku(&w)))
        }
        "odtworz" => match sciezki::odtworz(args, c, &cel, env) {
            Ok(s) => Ok(s),
            Err(BladW::Sciezki(e)) => Ok(format!("BŁĄD sciezka: {e}")),
            Err(e) => Err(e),
        },
        _ => {
            let Some(Value::Array(kroki_val)) = args.get("kroki") else {
                return Ok(
                    "BŁĄD kroki: podaj `kroki` (lista działań, najwyżej 20)".to_owned()
                );
            };
            if kroki_val.is_empty() {
                return Ok(
                    "BŁĄD kroki: podaj `kroki` (lista działań, najwyżej 20)".to_owned()
                );
            }
            let kroki = kroki_val.clone();
            let mut a = cel.clone();
            a.insert("steps".to_owned(), Value::Array(kroki.clone()));
            let migawka = c
                .dane
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .migawka
                .clone();
            if let Some(mig) = migawka {
                if prawda(&mig) {
                    a.insert("snapshot_id".to_owned(), mig);
                }
            }
            if matches!(args.get("obserwuj"), Some(Value::Bool(true))) {
                let mut obs = Map::new();
                obs.insert("max_elements".to_owned(), Value::from(maks(args)));
                a.insert("observe".to_owned(), Value::Object(obs));
            }
            if matches!(
                args.get("stop_on"),
                Some(Value::String(s)) if s.as_str() == "error" || s.as_str() == "refusal"
            ) {
                a.insert(
                    "stop_on".to_owned(),
                    args.get("stop_on").cloned().unwrap_or(Value::Null),
                );
            }
            let przed = c
                .dane
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .elementy
                .clone();
            let w = c.narzedzie("run_steps", &Value::Object(a), CZAS_KROKI)?;
            let sc: Map<String, Value> = match w.get("structuredContent") {
                Some(Value::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            if !sc.contains_key("steps") {
                return Ok(blad_wynik(&w));
            }
            let poczta_aktywna = c
                .dane
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .poczta_3ds
                .is_some();
            if !poczta_aktywna {
                let _ = sciezki::nagraj_paczke(c, &kroki, &sc, &przed);
            }
            let tekst = tekst_wyniku(&w);
            let mut linie: Vec<String> = Vec::new();
            for linia in jarvo_rdzen::fundament::tekst::linie(&tekst) {
                if linia.starts_with("obserwacja:") {
                    break;
                }
                linie.push(linia.to_owned());
            }
            let obs_val: Option<Map<String, Value>> = sc
                .get("observation")
                .and_then(Value::as_object)
                .cloned();
            if let Some(obs) = obs_val {
                if !obs.is_empty()
                    && obs.get("ok").is_some_and(prawda)
                    && obs.get("snapshot_id").is_some_and(prawda)
                {
                    let obs_v = Value::Object(obs.clone());
                    zapamietaj_migawke(c, &obs_v)?;
                    linie.push("obserwacja po krokach:".to_owned());
                    linie.extend(opis_migawki(&obs_v)?);
                } else if !obs.is_empty() {
                    linie.push(format!(
                        "obserwacja: BŁĄD {}",
                        tekst_or_pusty(obs.get("message"))
                    ));
                }
            }
            if let Some(d) = dalej_tekst(sc.get("next_step")) {
                linie.push(d.to_owned());
            }
            let mut bank: Option<Value> = None;
            if let Some(Value::Array(steps)) = sc.get("steps") {
                for r in steps {
                    if let Some(rm) = r.as_object() {
                        if let Some(v) = rm.get("bank_po_kliku") {
                            if prawda(v) {
                                bank = Some(v.clone());
                                break;
                            }
                        }
                    }
                }
            }
            if let Some(bank_val) = bank {
                if !w.get("isError").is_some_and(prawda) {
                    match autoryzacja(c, Some(&bank_val), true) {
                        Ok(s) => linie.push(s),
                        Err(BladW::Klient(_)) => {
                            c.zamknij();
                            linie.push(
                                "Po próbie płatności utracono połączenie. Sprawdź stan zamówienia, nie ponawiaj kliknięcia."
                                    .to_owned(),
                            );
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
            Ok(linie.join("\n"))
        }
    }
}
