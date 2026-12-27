use super::*;
use crate::sterownik::akcje::str_wartosci;

use jarvo_fundament::json::tekst_pythona;
use jarvo_fundament::system::{py_strip, repr_napisu};

use super::mysz::ma_dialog;

fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(v) if prawda(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn str_or_default(v: Option<&Value>, domyslny: &str) -> String {
    let s = str_or_empty(v);
    if s.is_empty() { domyslny.to_owned() } else { s }
}

fn modyfikator_indeks(nazwa: &str) -> Option<usize> {
    let k = py_strip(nazwa).to_lowercase();
    MODYFIKATORY.iter().position(|(n, _)| *n == k.as_str())
}

fn czy_modyfikator(nazwa: &str) -> bool {
    modyfikator_indeks(nazwa).is_some()
}

/// Nazwa klawisza bez spacji z brzegów; sama spacja to klawisz `space`.
fn nazwa_klawisza(nazwa: &str) -> &str {
    if nazwa == " " { "space" } else { py_strip(nazwa) }
}

fn lista_str(v: Option<&Value>) -> Vec<String> {
    let Some(v) = v else {
        return Vec::new();
    };
    if !prawda(v) {
        return Vec::new();
    }
    match v {
        Value::Array(a) => a.iter().map(tekst_pythona).collect(),
        Value::String(s) => s.chars().map(|c| c.to_string()).collect(),
        Value::Object(o) => o.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

fn zdarzenie_klawisza(typ: &str, key: &str, code: &str, vk: i64, mody: i64, tekst: Option<&str>) -> Value {
    let mut mapa = Map::new();
    mapa.insert("type".to_owned(), Value::String(typ.to_owned()));
    mapa.insert("key".to_owned(), Value::String(key.to_owned()));
    mapa.insert("code".to_owned(), Value::String(code.to_owned()));
    mapa.insert("windowsVirtualKeyCode".to_owned(), json!(vk));
    mapa.insert("modifiers".to_owned(), json!(mody));
    if let Some(t) = tekst {
        mapa.insert("text".to_owned(), Value::String(t.to_owned()));
        mapa.insert("unmodifiedText".to_owned(), Value::String(t.to_owned()));
    }
    Value::Object(mapa)
}

impl Sterownik {
    pub(crate) fn klawisz(&self, okno: &Okno, nazwa: &str, mody: &[String]) -> Wynik<()> {
        let mut maska = 0i64;
        let mut modyfikatory: Vec<usize> = Vec::new();
        for indeks in mody.iter().filter_map(|m| modyfikator_indeks(m)) {
            let bit = MODYFIKATORY[indeks].1.0;
            if maska & bit == 0 {
                maska |= bit;
                modyfikatory.push(indeks);
            }
        }
        // nieznany klawisz odpada przed pierwszym zdarzeniem: strona nie zostaje z wciśniętym Ctrl
        let k = nazwa_klawisza(nazwa);
        let k_low = k.to_lowercase();
        let info_indeks = KLAWISZE.iter().position(|(n, _)| *n == k_low.as_str());
        let (key, code, vk, tekst): (String, String, i64, Option<String>) = if let Some(indeks) = info_indeks {
            let info = &KLAWISZE[indeks].1;
            (info.0.to_owned(), info.1.to_owned(), info.2, info.3.map(str::to_owned))
        } else if k.chars().count() == 1 {
            let mut znak = k.chars().next().unwrap().to_string();
            if (maska & 8) != 0 && znak.chars().all(|c| c.is_alphabetic()) {
                znak = znak.to_uppercase();
            }
            let alfa = !znak.is_empty() && znak.chars().all(|c| c.is_alphabetic());
            let cyfra = !znak.is_empty() && znak.chars().all(|c| c.is_numeric());
            let kod = if alfa {
                format!("Key{}", znak.to_uppercase())
            } else if cyfra {
                format!("Digit{znak}")
            } else {
                String::new()
            };
            let vk = if !znak.is_empty() && znak.chars().all(|c| c.is_alphanumeric()) {
                let gorne = znak.to_uppercase();
                let mut iter = gorne.chars();
                match (iter.next(), iter.next()) {
                    (Some(c), None) => c as i64,
                    _ => 0,
                }
            } else {
                0
            };
            let tekst = Some(znak.clone());
            (znak, kod, vk, tekst)
        } else {
            return Err(Blad::nowy("klawisz", format!("nieznany klawisz {}", repr_napisu(k))));
        };
        let drukuje = tekst.is_some() && (maska & (1 | 2 | 4)) == 0;
        let typ = if drukuje { "keyDown" } else { "rawKeyDown" };
        let zdarzenie = zdarzenie_klawisza(
            typ,
            &key,
            &code,
            vk,
            maska,
            if drukuje { tekst.as_deref() } else { None },
        );
        let mut wcisniete = 0;
        let mut trzymane = 0i64;
        let wynik = (|| -> Wynik<()> {
            for indeks in &modyfikatory {
                let info = &MODYFIKATORY[*indeks].1;
                trzymane |= info.0;
                wcisniete += 1;
                let dol = zdarzenie_klawisza("rawKeyDown", info.1, info.2, info.3, trzymane, None);
                self.wejscie(okno, "Input.dispatchKeyEvent", dol, None)?;
            }
            self.wejscie(okno, "Input.dispatchKeyEvent", zdarzenie, None)?;
            if !ma_dialog(okno) {
                let up = zdarzenie_klawisza("keyUp", &key, &code, vk, maska, None);
                self.wejscie(okno, "Input.dispatchKeyEvent", up, None)?;
            }
            Ok(())
        })();
        // modyfikatory puszczamy także po błędzie, a zgłaszamy pierwszy błąd
        let mut puszczenie = Ok(());
        for indeks in modyfikatory[..wcisniete].iter().rev() {
            let info = &MODYFIKATORY[*indeks].1;
            trzymane &= !info.0;
            if !ma_dialog(okno) {
                let up = zdarzenie_klawisza("keyUp", info.1, info.2, info.3, trzymane, None);
                puszczenie = puszczenie.and(self.wejscie(okno, "Input.dispatchKeyEvent", up, None).map(|_| ()));
            }
        }
        wynik.and(puszczenie)
    }

    pub(crate) fn obsluz_dialog(&self, okno: &Okno, przyjmij: bool) -> Wynik<Value> {
        let dialog = {
            let d = okno.stan();
            d.dialog.clone()
        };
        let d_obj = dialog.as_ref().filter(|v| prawda(v)).and_then(Value::as_object);
        let mut params = Map::new();
        params.insert("accept".to_owned(), Value::Bool(przyjmij));
        if przyjmij && d_obj.and_then(|m| m.get("typ")).and_then(Value::as_str) == Some("prompt") {
            let wartosc = match d_obj.and_then(|m| m.get("tekst")) {
                Some(v) if !v.is_null() => str_wartosci(Some(v)),
                _ => match d_obj.and_then(|m| m.get("domyslny")) {
                    Some(v) if prawda(v) => str_wartosci(Some(v)),
                    _ => String::new(),
                },
            };
            params.insert("promptText".to_owned(), Value::String(wartosc));
        }
        let sesja_val = match d_obj.and_then(|m| m.get("sesja")) {
            Some(v) if prawda(v) => v.clone(),
            _ => Value::String(okno.sesja.clone()),
        };
        let sesja_opt = if prawda(&sesja_val) { Some(sesja_val) } else { None };
        if let Err(e) = self.b.wyslij(
            "Page.handleJavaScriptDialog",
            Value::Object(params),
            sesja_opt,
            None,
            &mut || Ok(()),
        ) {
            return Err(self.blad_z_cdp(e));
        }
        {
            let mut d = okno.stan();
            d.dialog = None;
        }
        Ok(wynik(
            format!("okno JavaScript zamknięte ({})", if przyjmij { "OK" } else { "Anuluj" }),
            json!({"effect": "confirmed", "path": "cdp"}),
        ))
    }

    pub(crate) fn press_key(&self, args: &Value, hotkey: bool) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        let (klawisz, mody): (String, Vec<String>) = if hotkey {
            let klawisze = lista_str(args.get("keys"));
            let mody: Vec<String> = klawisze.iter().filter(|k| czy_modyfikator(k)).cloned().collect();
            let mut reszta: Vec<String> = klawisze.iter().filter(|k| !czy_modyfikator(k)).cloned().collect();
            let Some(klawisz) = reszta.pop() else {
                return Ok(blad("klawisz", "hotkey: brak klawisza poza modyfikatorami", json!({})));
            };
            (klawisz, mody)
        } else {
            (str_or_empty(args.get("key")), lista_str(args.get("modifiers")))
        };
        if ma_dialog(&okno) {
            let k = py_strip(&klawisz).to_lowercase();
            if matches!(k.as_str(), "return" | "enter" | "kp_enter") {
                return self.obsluz_dialog(&okno, true);
            }
            if matches!(k.as_str(), "escape" | "esc") {
                return self.obsluz_dialog(&okno, false);
            }
            return Ok(blad(
                "cel",
                "okno JavaScript: Enter (OK) albo Escape (Anuluj)",
                json!({}),
            ));
        }
        let zakazany = mody.iter().any(|m| {
            matches!(
                py_strip(m).to_lowercase().as_str(),
                "ctrl" | "control" | "alt" | "option" | "cmd" | "command" | "meta" | "super" | "win"
            )
        });
        let k = nazwa_klawisza(&klawisz);
        let drukowany = k.chars().count() == 1 && !zakazany;
        let k_low = k.to_lowercase();
        let aktywujacy = AKTYWUJACE.contains(&k_low.as_str()) || drukowany;
        let delivery = str_or_default(args.get("delivery_mode"), "background");
        let ma_element = args.get("element_token").map(prawda).unwrap_or(false)
            || args.get("element_index").map(|v| !v.is_null()).unwrap_or(false);
        if ma_element {
            let (x, y, el) = self.punkt_celu(&okno, args, "press_key", true)?;
            if el.as_ref().is_some_and(|c| c.0.as_str() == "pasek") {
                {
                    let mut d = okno.stan();
                    if d.pasek.is_none() {
                        d.pasek = Some(String::new());
                    }
                }
                return self.klawisz_w_pasku(&okno, &klawisz, &mody, &delivery);
            }
            {
                let mut d = okno.stan();
                d.pasek = None;
            }
            self.mysz(&okno, x, y, "left", 1, 0, None)?;
            if aktywujacy {
                self.sprawdz_fokus_w(&okno, el.as_ref())?;
            }
        } else {
            let pasek_brak = {
                let d = okno.stan();
                d.pasek.is_none()
            };
            if pasek_brak {
                self.przed(&okno);
            }
            if aktywujacy {
                self.sprawdz_fokus(&okno)?;
            }
            let pasek_jest = {
                let d = okno.stan();
                d.pasek.is_some()
            };
            if pasek_jest {
                return self.klawisz_w_pasku(&okno, &klawisz, &mody, &delivery);
            }
        }
        self.klawisz(&okno, &klawisz, &mody)?;
        let mut czesci = mody;
        czesci.push(klawisz);
        let opis = format!("klawisz {}", czesci.join("+"));
        self.po_dzialaniu(&okno, &opis, &delivery, json!({}))
    }
}
