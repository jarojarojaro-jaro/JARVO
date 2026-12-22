//! Ścieżki Komputera w wtyczce: nagrywanie kroków rozmowy, lista, zapis, odtworzenie i samonaprawa.
//! Logika plików i planowania jest w `jarvo_rdzen::komputer_sciezki`.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use jarvo_rdzen::komputer_sciezki as S;
use jarvo_rdzen::komputer_sciezki::BladSciezki;
use serde_json::{Map, Value};

use super::ekran::Env;
use super::klient::Klient;
use super::migawka::{maks, opis_migawki, zapamietaj_migawke};
use super::stale::*;

const BLAD_PARAMETRY: &str =
    "`parametry`: obiekt {nazwa: wartość}, nazwy małymi literami (fraza, cena_od, cena_do)";

fn dom_z_env(env: &Env) -> Result<PathBuf, jarvo_rdzen::Blad> {
    #[cfg(unix)]
    if let Some(home) = env.get("HOME") {
        return Ok(PathBuf::from(home));
    }
    #[cfg(windows)]
    if let Some(up) = env.get("USERPROFILE") {
        if !up.is_empty() {
            return Ok(PathBuf::from(up));
        }
    }
    jarvo_rdzen::system::dom()
}

fn plik_sciezek(env: &Env) -> Result<PathBuf, BladSciezki> {
    let hermes = env
        .get("HERMES_HOME")
        .map(jarvo_rdzen::system::py_strip)
        .unwrap_or("");
    let baza = if hermes.is_empty() {
        dom_z_env(env).map_err(BladSciezki::Blad)?.join(".hermes")
    } else {
        PathBuf::from(hermes)
    };
    let pelna = jarvo_rdzen::system::pathlib(baza.as_os_str()).join(S::PLIK);
    Ok(jarvo_rdzen::system::pathlib(pelna.as_os_str()))
}

fn wartosci(args: &Value) -> Result<Map<String, Value>, BladSciezki> {
    let Some(m) = args.as_object() else {
        return Err(BladSciezki::Wiadomosc(BLAD_PARAMETRY.to_owned()));
    };
    let Some(p) = m.get("parametry") else {
        return Ok(Map::new());
    };
    if p.is_null() {
        return Ok(Map::new());
    }
    let Some(pm) = p.as_object() else {
        return Err(BladSciezki::Wiadomosc(BLAD_PARAMETRY.to_owned()));
    };
    let mut wynik = Map::new();
    for (k, v) in pm {
        if !poprawna_nazwa_parametru(k) {
            return Err(BladSciezki::Wiadomosc(BLAD_PARAMETRY.to_owned()));
        }
        match v {
            Value::String(s) => {
                wynik.insert(k.clone(), Value::String(s.clone()));
            }
            Value::Number(_) => {
                wynik.insert(k.clone(), Value::String(tekst_py(Some(v))));
            }
            _ => return Err(BladSciezki::Wiadomosc(BLAD_PARAMETRY.to_owned())),
        }
    }
    Ok(wynik)
}

pub(crate) fn dopisz_adres(c: &Klient, url: &str) {
    let mut d = c.dane.lock().unwrap_or_else(|e| e.into_inner());
    let mut ostatni: Option<usize> = None;
    for (i, w) in d.nagranie.iter().enumerate() {
        let Some(obj) = w.as_object() else {
            return;
        };
        let Some(krok) = obj.get("krok") else {
            return;
        };
        match S::rozbierz(krok) {
            Ok((nazwa, _, _)) => {
                if nazwa.is_some() {
                    ostatni = Some(i);
                }
            }
            Err(_) => return,
        }
    }
    let Some(idx) = ostatni else {
        return;
    };
    if url.is_empty() {
        return;
    }
    let teraz = S::czysty_adres(url);
    let po_raw = d
        .nagranie
        .get(idx)
        .and_then(Value::as_object)
        .map(|m| tekst_or_pusty(m.get("po_adres")))
        .unwrap_or_default();
    let po = po_ostatnim(&po_raw).to_owned();
    let bez = po_ostatnim(&teraz).to_owned();
    let przed_raw = d
        .nagranie
        .get(idx)
        .and_then(Value::as_object)
        .map(|m| tekst_or_pusty(m.get("adres_przed")))
        .unwrap_or_default();
    let przed_czysty = S::czysty_adres(&przed_raw);
    let przed_bez = po_ostatnim(&przed_czysty).to_owned();
    let zmien = if !po.is_empty() {
        bez != po && bez.starts_with(&po)
    } else {
        bez != przed_bez
    };
    if zmien {
        if let Some(Value::Object(m)) = d.nagranie.get_mut(idx) {
            m.insert("po_adres".to_owned(), Value::String(teraz));
        }
    }
}

fn nagraj(c: &Klient, wpis: Value) {
    let mut d = c.dane.lock().unwrap_or_else(|e| e.into_inner());
    d.nagranie.push(wpis);
    let nadmiar = d.nagranie.len() as i64 - S::MAKS_NAGRANIE as i64;
    if nadmiar > 0 {
        let _ = d.nagranie.drain(0..nadmiar as usize);
        if let Some(Value::Object(n)) = d.naprawa.as_mut() {
            if !n.is_empty() {
                if let Some(start) = n.get("start").and_then(int_python) {
                    let nowy = (start - nadmiar).max(0);
                    n.insert("start".to_owned(), Value::from(nowy));
                }
            }
        }
    }
}

pub(crate) fn nagraj_krok(
    c: &Klient,
    krok: &Value,
    cel: Option<&Value>,
    adres_po: &str,
) -> Option<Value> {
    let adres = c.dane.lock().unwrap_or_else(|e| e.into_inner()).adres.clone();
    let wpis = match S::wpis_kroku(krok, cel, Some(adres.as_str()), adres_po) {
        Ok(mapa) => Value::Object(mapa),
        Err(_) => return None,
    };
    nagraj(c, wpis.clone());
    Some(wpis)
}

fn adres_z_paragonu(tekst: Option<&Value>) -> String {
    let s = tekst_or_pusty(tekst);
    adres_paragonu(&s).unwrap_or_default()
}

pub(crate) fn nagraj_paczke(
    c: &Klient,
    kroki: &[Value],
    sc: &Map<String, Value>,
    przed: &HashMap<i64, Value>,
) -> Result<(), BladW> {
    let steps: Vec<Value> = sc
        .get("steps")
        .filter(|v| prawda(v))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    for r in steps {
        let Some(r_obj) = r.as_object() else {
            return Err(BladW::Wiadomosc("krok paczki to nie obiekt".to_owned()));
        };
        let i = r_obj.get("index").and_then(int_any);
        if !r_obj.get("ok").is_some_and(prawda) {
            continue;
        }
        let Some(i) = i else {
            continue;
        };
        if i < 0 || i as usize >= kroki.len() {
            continue;
        }
        let idx = i as usize;
        let mut cel: Option<Value> = match r_obj.get("target") {
            Some(v) if v.is_object() => Some(v.clone()),
            _ => None,
        };
        if cel.is_none() {
            let nr = match S::rozbierz(&kroki[idx]) {
                Ok((_, a, _)) => a.get("element_index").cloned(),
                Err(_) => None,
            };
            let cel_z_przed = nr
                .as_ref()
                .and_then(int_any)
                .and_then(|nr_i| przed.get(&nr_i).cloned());
            cel = cel_z_przed;
        }
        let po = adres_z_paragonu(r_obj.get("message"));
        nagraj_krok(c, &kroki[idx], cel.as_ref(), &po);
        if !po.is_empty() {
            c.dane.lock().unwrap_or_else(|e| e.into_inner()).adres = po;
        }
    }
    Ok(())
}

pub(crate) fn lista(args: &Value, c: Option<&Klient>, env: &Env) -> Result<String, BladW> {
    let plik = plik_sciezek(env)?;
    let sciezki = S::wczytaj(Some(plik.as_path()))?;
    let nazwa = split_join(&tekst_or_pusty(args.get("nazwa")));
    if !nazwa.is_empty() {
        if let Some(sc) = sciezki.get(&nazwa) {
            return Ok(S::opis_sciezki(sc, true).join("\n"));
        }
        let mut zapisane: Vec<&String> = sciezki.keys().collect();
        zapisane.sort();
        let lista = if zapisane.is_empty() {
            "brak".to_owned()
        } else {
            zapisane
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        return Ok(format!(
            "BŁĄD sciezka: nie ma ścieżki „{nazwa}” (zapisane: {lista})"
        ));
    }
    let d = if args.get("domena").is_some_and(prawda) {
        let raw = tekst_or_pusty(args.get("domena"));
        let raw = jarvo_rdzen::system::py_strip(&raw);
        let ostatni = raw.rsplit("://").next().unwrap_or("");
        S::domena(&format!("https://{ostatni}"))
    } else {
        String::new()
    };
    let mut wybrane: Vec<&Value> = sciezki
        .values()
        .filter(|s| {
            d.is_empty()
                || s.get("domena")
                    .is_some_and(|v| rowne_py(v, &Value::String(d.clone())))
        })
        .collect();
    wybrane.sort_by(|a, b| {
        let ka = (tekst_py(a.get("domena")), tekst_py(a.get("nazwa")));
        let kb = (tekst_py(b.get("domena")), tekst_py(b.get("nazwa")));
        ka.cmp(&kb)
    });
    let mut linie: Vec<String> = Vec::new();
    let pierwsza = format!(
        "ścieżki{}: {}{}",
        if d.is_empty() {
            String::new()
        } else {
            format!(" {d}")
        },
        wybrane.len(),
        if wybrane.is_empty() {
            " (nowa ścieżka: przejdź ją idz/kroki, potem zapisz_sciezke)"
        } else {
            ""
        }
    );
    linie.push(pierwsza);
    for s in &wybrane {
        linie.extend(S::opis_sciezki(*s, false));
    }
    if !wybrane.is_empty() {
        linie.push("odtworz: {\"akcja\": \"odtworz\", \"nazwa\": …, \"parametry\": {…}}".to_owned());
    }
    if let Some(c) = c {
        let nagranie = c
            .dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .nagranie
            .clone();
        if !nagranie.is_empty() {
            let start = nagranie.len().saturating_sub(MAKS_POKAZ_NAGRANIA);
            let pokaz = &nagranie[start..];
            let pierwszy = start + 1;
            linie.push(format!(
                "nagranie tej rozmowy ({} udanych kroków; zapisz_sciezke bierze ciągłą pracę na domenie ostatniego kroku, `od` wybiera wpis):",
                nagranie.len()
            ));
            for (i, w) in pokaz.iter().enumerate() {
                let krok = w.get("krok").unwrap_or(&Value::Null);
                let domena = if w.get("domena").is_some_and(prawda) {
                    tekst_py(w.get("domena"))
                } else {
                    "?".to_owned()
                };
                let opc = if w.get("opcjonalny").is_some_and(prawda) {
                    " (opcjonalny)"
                } else {
                    ""
                };
                linie.push(format!(
                    "  {}. {} [{}]{}",
                    pierwszy + i,
                    S::opis_kroku(krok),
                    domena,
                    opc
                ));
            }
        }
    }
    Ok(linie.join("\n"))
}

pub(crate) fn zapisz_sciezke(args: &Value, c: Option<&Klient>, env: &Env) -> Result<String, BladW> {
    let plik = plik_sciezek(env)?;
    let nazwa = split_join(&tekst_or_pusty(args.get("nazwa")));
    let mut wartosci = wartosci(args)?;
    let od = args.get("od").and_then(int_not_bool);
    if let Some(c) = c {
        let nagranie_len = c
            .dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .nagranie
            .len();
        if nagranie_len > 0 && c.zyje() {
            let mut a = Map::new();
            a.insert("include_screenshot".to_owned(), Value::Bool(false));
            a.insert("max_elements".to_owned(), Value::from(1));
            if let Ok(w) = c.narzedzie("get_window_state", &Value::Object(a), CZAS_PATRZ) {
                if !w.get("isError").is_some_and(prawda) {
                    let url = w
                        .get("structuredContent")
                        .and_then(Value::as_object)
                        .and_then(|m| m.get("url"))
                        .filter(|v| prawda(v))
                        .map(|v| tekst_py(Some(v)));
                    if let Some(url) = url {
                        dopisz_adres(c, &url);
                    }
                }
            }
        }
    }
    let nagranie = match c {
        Some(c) => c
            .dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .nagranie
            .clone(),
        None => Vec::new(),
    };
    let stara = S::wczytaj(Some(plik.as_path()))?.get(&nazwa).cloned();
    let naprawa = match c {
        Some(c) => {
            let n = c
                .dane
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .naprawa
                .clone();
            match n {
                Some(v)
                    if prawda(&v)
                        && v.as_object()
                            .and_then(|m| m.get("nazwa"))
                            .is_some_and(|x| rowne_py(x, &Value::String(nazwa.clone())))
                        && od.is_none() =>
                {
                    Some(v)
                }
                _ => None,
            }
        }
        None => None,
    };
    let (wpisy, kroki) = if let Some(n_val) = &naprawa {
        let Some(n_obj) = n_val.as_object() else {
            return Err(BladW::Wiadomosc("naprawa to nie obiekt".to_owned()));
        };
        let n_wart = n_obj
            .get("wartosci")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let stare_wart = std::mem::take(&mut wartosci);
        let mut polaczone = n_wart;
        for (k, v) in stare_wart {
            polaczone.insert(k, v);
        }
        wartosci = polaczone;
        let start = n_obj
            .get("start")
            .and_then(int_python)
            .unwrap_or(0);
        let wpisy = slice_od(&nagranie, start);
        let mut kroki = n_obj
            .get("prefiks")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let dol = S::kroki_sciezki(&wpisy, &wartosci, false)?;
        kroki.extend(dol);
        (wpisy, kroki)
    } else {
        let wpisy = S::odcinek(&nagranie, od)?;
        let kroki = S::kroki_sciezki(&wpisy, &wartosci, true)?;
        (wpisy, kroki)
    };
    let mut tajne: HashSet<String> = HashSet::new();
    for w in &wpisy {
        if let Some(v) = w.get("tajne") {
            if prawda(v) {
                match v {
                    Value::Array(a) => {
                        for t in a {
                            if let Value::String(s) = t {
                                tajne.insert(s.clone());
                            }
                        }
                    }
                    Value::String(s) => {
                        for c in s.chars() {
                            tajne.insert(c.to_string());
                        }
                    }
                    Value::Object(o) => {
                        for k in o.keys() {
                            tajne.insert(k.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let opis = tekst_or_pusty(args.get("opis"));
    let sprawdz = tekst_or_pusty(args.get("sprawdz"));
    let skrot = if naprawa.is_some() {
        String::new()
    } else {
        S::skrot(&wpisy, &wartosci)?
    };
    let mut sc = S::nowa_sciezka(&S::DaneNowejSciezki {
        nazwa: &nazwa,
        kroki: &kroki,
        parametry: &wartosci,
        opis: &opis,
        sprawdz: &sprawdz,
        tajne: &tajne,
        stara: stara.as_ref(),
        skrot: &skrot,
    })?;
    if naprawa.is_some() {
        let napr = int_or_zero(sc.get("naprawy")) + 1;
        sc.insert("naprawy".to_owned(), Value::from(napr));
    }
    S::zapisz(
        &Value::Object(sc.clone()),
        Some(plik.as_path()),
        &mut || Ok::<(), std::io::Error>(()),
    )?;
    if let Some(c) = c {
        let mut d = c.dane.lock().unwrap_or_else(|e| e.into_inner());
        d.nagranie.clear();
        d.naprawa = None;
    }
    let punkty: Vec<usize> = kroki
        .iter()
        .enumerate()
        .filter_map(|(i, k)| {
            let u = k.as_object()?.get("uwaga")?;
            if matches!(u, Value::String(s) if s.as_str() == "punkt") {
                Some(i + 1)
            } else {
                None
            }
        })
        .collect();
    let mut pierwsza = format!(
        "ok: ścieżka {}zapisana",
        if naprawa.is_some() {
            "poprawiona i "
        } else {
            ""
        }
    );
    if stara.as_ref().is_some_and(prawda) {
        pierwsza.push_str(" (nadpisana)");
    }
    let mut linie = vec![pierwsza];
    linie.extend(S::opis_sciezki(&Value::Object(sc.clone()), true));
    if !punkty.is_empty() {
        linie.push(format!(
            "uwaga: kroki {} klikają w punkt; po zmianie układu strony odtworz je odda",
            punkty
                .iter()
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    Ok(linie.join("\n"))
}

pub(crate) fn odtworz(
    args: &Value,
    c: &Klient,
    cel: &Map<String, Value>,
    env: &Env,
) -> Result<String, BladW> {
    let plik = plik_sciezek(env)?;
    let nazwa = split_join(&tekst_or_pusty(args.get("nazwa")));
    let sciezki = S::wczytaj(Some(plik.as_path()))?;
    let Some(sc_val) = sciezki.get(&nazwa).cloned() else {
        let mut zapisane: Vec<&String> = sciezki.keys().collect();
        zapisane.sort();
        let lista = if zapisane.is_empty() {
            "brak".to_owned()
        } else {
            zapisane
                .iter()
                .map(|s| s.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        };
        return Ok(format!(
            "BŁĄD sciezka: nie ma ścieżki „{nazwa}” (zapisane: {lista})"
        ));
    };
    let mut sc: Map<String, Value> = sc_val.as_object().cloned().unwrap_or_default();
    let kroki: Vec<Value> = sc
        .get("kroki")
        .filter(|v| prawda(v))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let len_krokow = kroki.len();
    let od_opt = match args.get("od") {
        None => Some(1i64),
        Some(v) => int_not_bool(v),
    };
    let Some(od) = od_opt else {
        return Ok(format!("BŁĄD od: numer kroku ścieżki 1–{len_krokow}"));
    };
    if od < 1 || i128::from(od) > len_krokow as i128 {
        return Ok(format!("BŁĄD od: numer kroku ścieżki 1–{len_krokow}"));
    }
    let wartosci = wartosci(args)?;
    let mut tajne: HashSet<String> = HashSet::new();
    if let Some(Value::Object(param)) = sc.get("parametry").filter(|v| prawda(v)) {
        for (n, v) in param {
            if let Some(m) = v.as_object() {
                if m.get("tajny").is_some_and(prawda) {
                    tajne.insert(n.clone());
                }
            }
        }
    }
    let obserwuj: Option<Value> = if matches!(args.get("obserwuj"), Some(Value::Bool(false))) {
        None
    } else {
        let mut m = Map::new();
        m.insert("max_elements".to_owned(), Value::from(maks(args)));
        Some(Value::Object(m))
    };
    let adres_przed = c
        .dane
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .adres
        .clone();
    let ze_skrotem = !args
        .as_object()
        .is_some_and(|m| m.contains_key("od"));
    let w = S::odtworz::<BladW>(
        &Value::Object(sc.clone()),
        &wartosci,
        od,
        &mut |a: &Value| -> Result<Value, BladW> {
            let mut mapa = cel.clone();
            if let Some(am) = a.as_object() {
                for (k, v) in am {
                    mapa.insert(k.clone(), v.clone());
                }
            }
            c.narzedzie("run_steps", &Value::Object(mapa), CZAS_KROKI)
        },
        obserwuj.as_ref(),
        ze_skrotem,
        &mut || Ok::<(), std::io::Error>(()),
    )?;
    let w_wartosci: Map<String, Value> = w
        .get("wartosci")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let wykonane: Vec<i64> = w
        .get("wykonane")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(int_not_bool).collect())
        .unwrap_or_default();
    let koniec_agenta = c
        .dane
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .nagranie
        .len();
    let pierwszy_wykonany = wykonane.first().copied();
    for i in &wykonane {
        let Some(idx) = indeks_py(kroki.len(), *i) else {
            continue;
        };
        let Some(k_obj) = kroki[idx].as_object() else {
            continue;
        };
        let Some(krok) = k_obj.get("krok") else {
            continue;
        };
        let wpis_krok = match S::wypelnij(krok, &w_wartosci, &tajne, true) {
            Ok(m) => m,
            Err(_) => continue,
        };
        let mut wpis = Map::new();
        wpis.insert("krok".to_owned(), Value::Object(wpis_krok));
        wpis.insert(
            "adres_przed".to_owned(),
            Value::String(if Some(*i) == pierwszy_wykonany {
                adres_przed.clone()
            } else {
                String::new()
            }),
        );
        let domena = match sc.get("domena") {
            Some(v) if prawda(v) => v.clone(),
            _ => Value::String(String::new()),
        };
        wpis.insert("domena".to_owned(), domena);
        for pole in ["po", "opcjonalny", "uwaga"] {
            if let Some(v) = k_obj.get(pole) {
                if prawda(v) {
                    wpis.insert(pole.to_owned(), v.clone());
                }
            }
        }
        nagraj(c, Value::Object(wpis));
    }
    if w.get("skrot").is_some_and(prawda) {
        let skrot_txt = tekst_py(w.get("skrot"));
        let mut nav = Map::new();
        nav.insert("url".to_owned(), Value::String(skrot_txt.clone()));
        let mut krok = Map::new();
        krok.insert("navigate".to_owned(), Value::Object(nav));
        nagraj_krok(c, &Value::Object(krok), None, &skrot_txt);
    }
    let obs_val: Option<Map<String, Value>> = w
        .get("wynik")
        .and_then(Value::as_object)
        .and_then(|m| m.get("structuredContent"))
        .and_then(Value::as_object)
        .and_then(|m| m.get("observation"))
        .and_then(Value::as_object)
        .cloned();
    let mut widok: Vec<String> = Vec::new();
    if let Some(obs) = obs_val {
        if !obs.is_empty() {
            let obs_v = Value::Object(obs.clone());
            if obs.get("ok").is_some_and(prawda) && obs.get("snapshot_id").is_some_and(prawda) {
                zapamietaj_migawke(c, &obs_v)?;
                widok = opis_migawki(&obs_v)?;
            } else {
                widok = vec![format!(
                    "widok strony: BŁĄD {}",
                    tekst_or_pusty(obs.get("message"))
                )];
            }
        }
    }
    let wykonane_len = wykonane.len();
    let mut wart_pary: Vec<(&String, &Value)> = w_wartosci.iter().collect();
    wart_pary.sort_by(|a, b| a.0.as_str().cmp(b.0.as_str()));
    let wart = wart_pary
        .iter()
        .map(|(k, v)| format!("{k}={}", tekst_py(Some(v))))
        .collect::<Vec<_>>()
        .join(", ");
    let pominiete: Vec<i64> = w
        .get("pominiete")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(int_not_bool).collect())
        .unwrap_or_default();
    let pomin = if !pominiete.is_empty() {
        format!(
            ", pominięte opcjonalne (nie było celu): {}",
            pominiete
                .iter()
                .map(|i| (i + 1).to_string())
                .collect::<Vec<_>>()
                .join(", ")
        )
    } else {
        String::new()
    };
    let sekundy = w.get("sekundy").and_then(Value::as_f64).unwrap_or(0.0);
    let mut naglowek = if w.get("skrot").is_some_and(prawda) {
        let skrot_txt = tekst_py(w.get("skrot"));
        let sprawdz_txt = tekst_py(sc.get("sprawdz"));
        format!(
            "ścieżka „{nazwa}” skrótem {skrot_txt} (adres i „{sprawdz_txt}” na stronie) w {sekundy:.1} s"
        )
    } else {
        let paczki = w
            .get("paczki")
            .map(|v| tekst_py(Some(v)))
            .unwrap_or_else(|| "None".to_owned());
        format!(
            "ścieżka „{nazwa}” kroki {od}–{len_krokow}: {wykonane_len} zrobione w {sekundy:.1} s (run_steps × {paczki}{pomin})"
        )
    };
    if !wart.is_empty() {
        naglowek.push_str(&format!("; parametry: {wart}"));
    }
    if w.get("skrot_nie").is_some_and(prawda) {
        naglowek.push_str(&format!(
            "; skrót nie pasował ({}), więc cała ścieżka",
            tekst_py(w.get("skrot_nie"))
        ));
    }
    if w.get("ok").is_some_and(prawda) {
        let mut linie = vec![format!("ok: {naglowek}")];
        let wynik_zapisu: Result<(), BladW> = (|| -> Result<(), BladW> {
            let n_opt = c
                .dane
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .naprawa
                .clone();
            if let Some(n_val) = n_opt {
                if let Some(n_obj) = n_val.as_object() {
                    let pasuje = n_obj
                        .get("nazwa")
                        .is_some_and(|x| rowne_py(x, &Value::String(nazwa.clone())))
                        && od > 1;
                    if pasuje {
                        let mut wart_n = n_obj
                            .get("wartosci")
                            .and_then(Value::as_object)
                            .cloned()
                            .unwrap_or_default();
                        for (k, v) in &w_wartosci {
                            wart_n.insert(k.clone(), v.clone());
                        }
                        let start = n_obj.get("start").and_then(int_python).unwrap_or(0);
                        let nagranie = c
                            .dane
                            .lock()
                            .unwrap_or_else(|e| e.into_inner())
                            .nagranie
                            .clone();
                        let (s, e) = zakres_py(nagranie.len(), start, Some(koniec_agenta as i64));
                        let wycinek = nagranie[s..e].to_vec();
                        let dol = S::kroki_sciezki(&wycinek, &wart_n, false)?;
                        let mut nowe = n_obj
                            .get("prefiks")
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        nowe.extend(dol);
                        let idx_od = (od as usize) - 1;
                        if idx_od <= kroki.len() {
                            nowe.extend_from_slice(&kroki[idx_od..]);
                        }
                        let opis_sc = sc
                            .get("opis")
                            .filter(|v| prawda(v))
                            .map(|v| tekst_py(Some(v)))
                            .unwrap_or_default();
                        let tajne_puste: HashSet<String> = HashSet::new();
                        let stare_sc = Value::Object(sc.clone());
                        let nowa = S::nowa_sciezka(&S::DaneNowejSciezki {
                            nazwa: &nazwa,
                            kroki: &nowe,
                            parametry: &wart_n,
                            opis: &opis_sc,
                            sprawdz: "",
                            tajne: &tajne_puste,
                            stara: Some(&stare_sc),
                            skrot: "",
                        })?;
                        sc = nowa;
                        let napr = int_or_zero(sc.get("naprawy")) + 1;
                        sc.insert("naprawy".to_owned(), Value::from(napr));
                        linie.push(format!(
                            "samonaprawa: ścieżka poprawiona i zapisana ({} kroków, naprawy: {})",
                            nowe.len(),
                            napr
                        ));
                    }
                }
            }
            c.dane.lock().unwrap_or_else(|e| e.into_inner()).naprawa = None;
            let uzycia = int_or_zero(sc.get("uzycia")) + 1;
            sc.insert("uzycia".to_owned(), Value::from(uzycia));
            S::zapisz(
                &Value::Object(sc.clone()),
                Some(plik.as_path()),
                &mut || Ok::<(), std::io::Error>(()),
            )?;
            Ok(())
        })();
        if let Err(e) = wynik_zapisu {
            match e {
                BladW::Sciezki(se) => linie.push(format!("uwaga: ścieżki nie zapisałem: {se}")),
                BladW::Os(msg) => linie.push(format!("uwaga: ścieżki nie zapisałem: {msg}")),
                inne => return Err(inne),
            }
        }
        if !widok.is_empty() {
            linie.push("widok strony po ścieżce:".to_owned());
            linie.extend(widok);
        }
        return Ok(linie.join("\n"));
    }
    let k = match w.get("stop").and_then(int_any) {
        Some(v) => v,
        None => od - 1,
    };
    let rodzaj = tekst_py(w.get("rodzaj"));
    let powod = tekst_py(w.get("powod"));
    let opis = if k < len_krokow as i64 {
        match indeks_py(len_krokow, k)
            .and_then(|idx| kroki[idx].as_object())
            .and_then(|m| m.get("krok"))
        {
            Some(v) => S::opis_kroku(v),
            None => String::new(),
        }
    } else {
        String::new()
    };
    let dalej = if k + 1 < len_krokow as i64 {
        format!("potem `odtworz` z \"od\": {}, żeby dokończyć", k + 2)
    } else {
        "potem `zapisz_sciezke` z tą samą nazwą".to_owned()
    };
    let mut linie = vec![naglowek];
    if rodzaj == "zasady" {
        c.dane.lock().unwrap_or_else(|e| e.into_inner()).naprawa = None;
        linie.push(format!(
            "krok {} ({}) zatrzymały twarde zasady: {}",
            k + 1,
            opis,
            powod
        ));
        if let Some(d) = dalej_tekst(w.get("next_step")) {
            linie.push(d.to_owned());
        }
        if k + 1 < len_krokow as i64
            && matches!(w.get("next_step"), Some(Value::String(s)) if s.as_str() == "ask_owner")
        {
            linie.push(format!(
                "Po kroku właściciela resztę przejdziesz `odtworz` z \"od\": {}.",
                k + 2
            ));
        }
    } else if rodzaj == "parametr" {
        let bez_tajnych = if k >= len_krokow as i64 {
            true
        } else {
            match indeks_py(len_krokow, k)
                .and_then(|idx| kroki[idx].as_object())
                .and_then(|m| m.get("krok"))
            {
                Some(krok) => {
                    let zn = S::znaczniki(krok);
                    !zn.iter().any(|n| tajne.contains(n))
                }
                None => false,
            }
        };
        c.dane.lock().unwrap_or_else(|e| e.into_inner()).naprawa = None;
        if bez_tajnych {
            linie.push(format!(
                "BŁĄD parametr: {}; podaj go w `parametry` (akcja=sciezki z nazwą pokazuje kroki)",
                powod
            ));
        } else {
            linie.push(format!(
                "krok {} ({}) wpisuje wartość tajną, której nie podałeś: zrób ten krok sam (pole może już wypełnić menedżer haseł przeglądarki), {}.",
                k + 1,
                opis,
                dalej
            ));
        }
    } else {
        let stop_pref = if k < 0 {
            ((len_krokow as i64 + k).max(0)) as usize
        } else {
            k.min(len_krokow as i64) as usize
        };
        let mut prefiks: Vec<Value> = kroki[..stop_pref]
            .iter()
            .map(|x| Value::Object(x.as_object().cloned().unwrap_or_default()))
            .collect();
        if rodzaj == "po" && !prefiks.is_empty() {
            let adres = c
                .dane
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .adres
                .clone();
            let po = S::wzor_po(&adres, &w_wartosci);
            if !po.is_empty() {
                if let Some(Value::Object(m)) = prefiks.last_mut() {
                    m.insert("po".to_owned(), Value::String(po));
                }
            } else if let Some(Value::Object(m)) = prefiks.last_mut() {
                m.remove("po");
            }
        }
        let start = c
            .dane
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .nagranie
            .len();
        let mut naprawa_map = Map::new();
        naprawa_map.insert("nazwa".to_owned(), Value::String(nazwa.clone()));
        naprawa_map.insert("prefiks".to_owned(), Value::Array(prefiks));
        naprawa_map.insert("start".to_owned(), Value::from(start as i64));
        naprawa_map.insert("wartosci".to_owned(), Value::Object(w_wartosci.clone()));
        c.dane.lock().unwrap_or_else(|e| e.into_inner()).naprawa =
            Some(Value::Object(naprawa_map));
        if rodzaj == "po" {
            let poprzedni = if k != 0 {
                match indeks_py(len_krokow, k - 1)
                    .and_then(|idx| kroki[idx].as_object())
                    .and_then(|m| m.get("po"))
                {
                    Some(v) => tekst_py(Some(v)),
                    None => "None".to_owned(),
                }
            } else {
                String::new()
            };
            let adres = c
                .dane
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .adres
                .clone();
            linie.push(format!(
                "po kroku {} strona nie jest tą z zapisu (adres {}, jest {}): {}",
                k, poprzedni, adres, powod
            ));
        } else if rodzaj == "sprawdz" {
            let sprawdz_txt = tekst_py(sc.get("sprawdz"));
            linie.push(format!(
                "po ostatnim kroku nie ma na stronie „{sprawdz_txt}”: {powod}"
            ));
        } else {
            linie.push(format!(
                "krok {} z {} ({}) nie pasuje do strony: {}",
                k + 1,
                len_krokow,
                opis,
                powod
            ));
        }
        if k < len_krokow as i64 {
            linie.push(format!(
                "Samonaprawa: zrób sam na widoku poniżej to, co miał zrobić krok {} (`kroki`, cel napisem z widoku), {}; ścieżka zapisze się poprawiona. Gdy dalej też nie pasuje, dokończ sam i `zapisz_sciezke` z tą samą nazwą.",
                k + 1,
                dalej
            ));
        } else {
            linie.push(
                "Samonaprawa: dokończ sam na widoku poniżej i `zapisz_sciezke` z tą samą nazwą (z nowym `sprawdz`, jeśli strona pisze to inaczej); ścieżka zapisze się poprawiona."
                    .to_owned(),
            );
        }
    }
    if !widok.is_empty() {
        linie.push("widok strony:".to_owned());
        linie.extend(widok);
    }
    Ok(linie.join("\n"))
}

