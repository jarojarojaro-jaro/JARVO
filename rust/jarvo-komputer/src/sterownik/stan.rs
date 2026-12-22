use super::*;

use base64::Engine;
use jarvo_rdzen::fundament::json::{dumps, prawdziwa as prawda_json, tekst_pythona, zaokraglij};
use jarvo_rdzen::system::py_strip;

use super::obraz::{rozmiar_png, zamaz_prostokaty_png};

fn na_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

fn tekst_lub_pusty(v: Option<&Value>) -> String {
    match v {
        Some(v) if prawda_json(v) => match v {
            Value::String(s) => s.clone(),
            _ => tekst_pythona(v),
        },
        _ => String::new(),
    }
}

fn str_pythona(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".to_string(),
        Some(Value::String(s)) => s.clone(),
        Some(v) => tekst_pythona(v),
    }
}

fn przycij(tekst: &str, n: usize) -> String {
    tekst.chars().take(n).collect()
}

fn warianty_karty(wartosc: &str) -> Vec<String> {
    let mut wynik = vec![wartosc.to_string()];
    let znaki: Vec<char> = wartosc.chars().collect();
    let n = znaki.len();
    if n == 0 {
        return wynik;
    }
    let same_cyfry = znaki.iter().all(|c| c.is_ascii_digit());
    if same_cyfry {
        if (13..=19).contains(&n) {
            for sep in [' ', '-'] {
                let mut grupy = String::with_capacity(n + n / 4);
                for (i, c) in znaki.iter().enumerate() {
                    if i > 0 && i % 4 == 0 {
                        grupy.push(sep);
                    }
                    grupy.push(*c);
                }
                wynik.push(grupy);
                if n == 15 {
                    let mut amex = String::with_capacity(n + 2);
                    for (i, c) in znaki.iter().enumerate() {
                        if i == 4 || i == 10 {
                            amex.push(sep);
                        }
                        amex.push(*c);
                    }
                    wynik.push(amex);
                }
            }
        }
        if n == 4 || n == 6 {
            let a: String = znaki[0..2].iter().collect();
            let b: String = znaki[2..].iter().collect();
            wynik.push(format!("{a}/{b}"));
            wynik.push(format!("{a} / {b}"));
            wynik.push(format!("{a}-{b}"));
            wynik.push(format!("{a} - {b}"));
        }
    }
    wynik
}

fn znajdz_przesuniecie(
    przes: &HashMap<String, (f64, f64)>,
    sesja: &str,
    ramka: &str,
) -> Option<(f64, f64)> {
    if let Some(p) = przes.get(&format!("{sesja}|{ramka}")) {
        return Some(*p);
    }
    for separator in [':', '\0', '\u{1f}', '/', ',', '\t', '\n'] {
        if let Some(p) = przes.get(&format!("{sesja}{separator}{ramka}")) {
            return Some(*p);
        }
    }
    if let Some(p) = przes.get(ramka) {
        return Some(*p);
    }
    if let Some(p) = przes.get(&format!("{sesja}{ramka}")) {
        return Some(*p);
    }
    None
}

fn token_hex(ile: usize) -> Wynik<String> {
    let mut bajty = vec![0u8; ile];
    getrandom::getrandom(&mut bajty)
        .map_err(|e| Blad::nowy("los", format!("brak losowości: {}", e.to_string())))?;
    let mut wynik = String::with_capacity(ile * 2);
    for b in bajty {
        wynik.push_str(&format!("{b:02x}"));
    }
    Ok(wynik)
}

impl Sterownik {
    pub(crate) fn pola_z_jawnym_haslem(
        &self,
        okno: &Okno,
    ) -> (Vec<(f64, f64, f64, f64)>, bool) {
        let hasla: Vec<String> = {
            let guard = zamek(&self.wpisane_hasla);
            guard.iter().cloned().collect()
        };
        let karty: Vec<String> = {
            let guard = zamek(&self.wpisane_karty);
            guard.iter().cloned().collect()
        };
        if hasla.is_empty() && karty.is_empty() {
            return (Vec::new(), false);
        }
        let mut tajne = hasla;
        for karta in karty {
            tajne.extend(warianty_karty(&karta));
        }
        tajne.retain(|s| !s.is_empty());
        tajne.sort();
        tajne.dedup();
        let hasla_val = Value::Array(tajne.into_iter().map(Value::String).collect());
        let hasla_json = dumps(&hasla_val, true, false, None);
        let wyrazenie = format!("({JS_JAWNE_HASLA})({hasla_json})");
        let ramki = self.ramki_okna(okno);
        if ramki.is_empty() {
            return (Vec::new(), true);
        }
        let mut znalezione: Vec<(usize, Vec<Value>)> = Vec::new();
        let mut niepewne = false;
        for (idx, r) in ramki.iter().enumerate() {
            let Some(sesja) = r.get("sesja").and_then(Value::as_str) else {
                return (Vec::new(), true);
            };
            let Some(ramka) = r.get("ramka").and_then(Value::as_str) else {
                return (Vec::new(), true);
            };
            let Ok(ctx) = self.swiat(okno, sesja, Some(ramka)) else {
                return (Vec::new(), true);
            };
            let params = json!({
                "expression": wyrazenie.clone(),
                "contextId": ctx,
                "returnByValue": true
            });
            let Ok(odp) = self.cdp_czas(sesja, "Runtime.evaluate", params, 5.0) else {
                return (Vec::new(), true);
            };
            if odp.get("exceptionDetails").is_some_and(prawda_json) {
                return (Vec::new(), true);
            }
            let Some(val) = odp.get("result").and_then(|res| res.get("value")) else {
                return (Vec::new(), true);
            };
            let Some(obj) = val.as_object() else {
                return (Vec::new(), true);
            };
            if obj.get("niepewne").is_some_and(prawda_json) {
                niepewne = true;
            }
            if let Some(prosty) = obj.get("prostokaty").and_then(Value::as_array) {
                if !prosty.is_empty() {
                    znalezione.push((idx, prosty.clone()));
                }
            }
        }
        if niepewne {
            return (Vec::new(), true);
        }
        if znalezione.is_empty() {
            return (Vec::new(), false);
        }
        let mut snapy: HashMap<String, Value> = HashMap::new();
        let potrzeba_przes = znalezione
            .iter()
            .any(|(idx, _)| !ramki[*idx].get("korzen").is_some_and(prawda_json));
        let mut przes: HashMap<String, (f64, f64)> = HashMap::new();
        if potrzeba_przes {
            for r in &ramki {
                let Some(sesja) = r.get("sesja").and_then(Value::as_str) else {
                    return (Vec::new(), true);
                };
                if !snapy.contains_key(sesja) {
                    match self.snapshot(sesja) {
                        Ok(s) => {
                            snapy.insert(sesja.to_string(), s);
                        }
                        Err(_) => return (Vec::new(), true),
                    }
                }
            }
            przes = self.przesuniecia(okno, &ramki, &snapy);
        }
        let mut wynik: Vec<(f64, f64, f64, f64)> = Vec::new();
        for (idx, prosty) in &znalezione {
            let r = &ramki[*idx];
            let korzen = r.get("korzen").is_some_and(prawda_json);
            let (dx, dy) = if korzen {
                (0.0, 0.0)
            } else {
                let sesja = r.get("sesja").and_then(Value::as_str).unwrap_or("");
                let ramka = r.get("ramka").and_then(Value::as_str).unwrap_or("");
                let Some(p) = znajdz_przesuniecie(&przes, sesja, ramka) else {
                    return (Vec::new(), true);
                };
                let mut sx = 0.0;
                let mut sy = 0.0;
                if let Some(dokumenty) = snapy
                    .get(sesja)
                    .and_then(|s| s.get("dokumenty"))
                    .and_then(Value::as_array)
                {
                    for d in dokumenty {
                        if d.get("ramka").and_then(Value::as_str) == Some(ramka) {
                            if let Some(arr) = d.get("przewiniecie").and_then(Value::as_array) {
                                if arr.len() >= 2 {
                                    if let (Some(x), Some(y)) =
                                        (na_f64(&arr[0]), na_f64(&arr[1]))
                                    {
                                        sx = x;
                                        sy = y;
                                    }
                                }
                            }
                            break;
                        }
                    }
                }
                (p.0 + sx, p.1 + sy)
            };
            for pr in prosty {
                let Some(arr) = pr.as_array() else {
                    return (Vec::new(), true);
                };
                if arr.len() != 4 {
                    return (Vec::new(), true);
                }
                let (Some(x), Some(y), Some(w), Some(h)) = (
                    na_f64(&arr[0]),
                    na_f64(&arr[1]),
                    na_f64(&arr[2]),
                    na_f64(&arr[3]),
                ) else {
                    return (Vec::new(), true);
                };
                wynik.push((x + dx, y + dy, w, h));
            }
        }
        (wynik, false)
    }

    pub(crate) fn zrzut(
        &self,
        okno: &Okno,
        maks_wymiar: Option<i64>,
    ) -> Wynik<(Option<String>, i64, i64, Option<String>)> {
        if self.aktywne_okno(None) != Some(okno.nr) {
            let hq = okno.stan().wlasciciel.is_none();
            self.aktywuj(okno, hq);
        }
        let (prostokaty, niepewne) = self.pola_z_jawnym_haslem(okno);
        if niepewne {
            return Ok((None, 0, 0, Some(POWOD_ZRZUTU_HASLA.to_string())));
        }
        let met = self.cdp(&okno.sesja, "Page.getLayoutMetrics", json!({}))?;
        let (r_sz, r_wy) = {
            let d = okno.stan();
            d.rozmiar
        };
        let puste = Map::new();
        let v = met
            .get("cssVisualViewport")
            .filter(|x| prawda_json(*x))
            .or_else(|| {
                met.get("cssLayoutViewport")
                    .filter(|x| prawda_json(*x))
            })
            .and_then(Value::as_object)
            .unwrap_or(&puste);
        let sz = v
            .get("clientWidth")
            .filter(|x| prawda_json(*x))
            .and_then(na_f64)
            .unwrap_or(r_sz);
        let wy = v
            .get("clientHeight")
            .filter(|x| prawda_json(*x))
            .and_then(na_f64)
            .unwrap_or(r_wy);
        {
            let mut d = okno.stan();
            d.rozmiar = (sz, wy);
            d.zmierzone = true;
        }
        let mut skala = 1.0;
        if let Some(m) = maks_wymiar {
            let m = m as f64;
            if m != 0.0 && sz.max(wy) > m {
                skala = m / sz.max(wy);
            }
        }
        let mut params = Map::new();
        params.insert("format".to_string(), Value::String("png".to_string()));
        params.insert(
            "captureBeyondViewport".to_string(),
            Value::Bool(false),
        );
        if skala != 1.0 {
            let mut clip = Map::new();
            let px = v
                .get("pageX")
                .filter(|x| prawda_json(*x))
                .and_then(na_f64)
                .unwrap_or(0.0);
            let py = v
                .get("pageY")
                .filter(|x| prawda_json(*x))
                .and_then(na_f64)
                .unwrap_or(0.0);
            clip.insert("x".to_string(), json!(px));
            clip.insert("y".to_string(), json!(py));
            clip.insert("width".to_string(), json!(sz));
            clip.insert("height".to_string(), json!(wy));
            clip.insert("scale".to_string(), json!(skala));
            params.insert("clip".to_string(), Value::Object(clip));
        }
        let odp = self.cdp_czas(
            &okno.sesja,
            "Page.captureScreenshot",
            Value::Object(params),
            15.0,
        )?;
        let Some(dane_oryg) = odp.get("data").and_then(Value::as_str) else {
            return Err(Blad::nowy("cdp", "zrzut bez danych"));
        };
        let mut dane = dane_oryg.to_string();
        let prefiks: String = dane.chars().take(64).collect();
        let uzupelnienie = (4 - prefiks.chars().count() % 4) % 4;
        let prefiks_b64 = format!("{prefiks}{}", "=".repeat(uzupelnienie));
        let (szer, wys) = match base64::engine::general_purpose::STANDARD
            .decode(prefiks_b64.as_bytes())
        {
            Ok(b) => rozmiar_png(&b),
            Err(_) => (0, 0),
        };
        if szer != 0 && sz != 0.0 {
            let mut d = okno.stan();
            d.skala = szer as f64 / sz;
        }
        if !prostokaty.is_empty() {
            let skala_okna = {
                let d = okno.stan();
                d.skala
            };
            let mut widoczne_px: Vec<(i64, i64, i64, i64)> = Vec::new();
            for (x, y, w, h) in prostokaty {
                if x + w <= 0.0 || y + h <= 0.0 || x >= sz || y >= wy {
                    continue;
                }
                if skala_okna <= 0.0 || szer <= 0 || wys <= 0 {
                    return Ok((None, 0, 0, Some(POWOD_ZRZUTU_HASLA.to_string())));
                }
                let px = ((x - 2.0) * skala_okna).floor() as i64;
                let py = ((y - 2.0) * skala_okna).floor() as i64;
                let pw = ((w + 4.0) * skala_okna).ceil() as i64;
                let ph = ((h + 4.0) * skala_okna).ceil() as i64;
                widoczne_px.push((px, py, pw, ph));
            }
            if !widoczne_px.is_empty() {
                let Some(pelne) = base64::engine::general_purpose::STANDARD
                    .decode(dane.as_bytes())
                    .ok()
                else {
                    return Ok((None, 0, 0, Some(POWOD_ZRZUTU_HASLA.to_string())));
                };
                let Some(zamazane) = zamaz_prostokaty_png(&pelne, &widoczne_px) else {
                    return Ok((None, 0, 0, Some(POWOD_ZRZUTU_HASLA.to_string())));
                };
                dane = base64::engine::general_purpose::STANDARD.encode(zamazane);
            }
        }
        Ok((Some(dane), szer, wys, None))
    }

    pub(crate) fn rejestruj(
        &self,
        okno: &Okno,
        elementy: &mut [Value],
        mapa: Mapa,
    ) -> Wynik<String> {
        let sid = format!("s{}", token_hex(6)?);
        for el in elementy.iter_mut() {
            if let Some(obj) = el.as_object_mut() {
                let indeks = obj
                    .get("element_index")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                obj.insert(
                    "element_token".to_string(),
                    Value::String(format!("{sid}:{indeks}")),
                );
            }
        }
        let migawka = Migawka {
            nr: okno.nr,
            elementy: elementy.to_vec(),
            mapa,
        };
        let mut stan = self.stan();
        stan.migawki.insert(sid.clone(), Arc::new(migawka));
        while stan.migawki.len() > MAKS_MIGAWEK {
            let _ = stan.migawki.shift_remove_index(0);
        }
        Ok(sid)
    }

    pub(crate) fn migawka_dialogu(&self, okno: &Okno) -> Vec<Value> {
        let dialog_val = {
            let d = okno.stan();
            d.dialog.clone()
        };
        let d = dialog_val.as_ref().and_then(Value::as_object);
        let wiad_surowy = tekst_lub_pusty(d.and_then(|m| m.get("wiadomosc")));
        let wiad = przycij(&self.bez_karty(&wiad_surowy), MAKS_NAPIS);
        let mut elementy = vec![json!({
            "element_index": 0,
            "depth": 0,
            "role": "dialog",
            "label": wiad.clone(),
            "in_web_content": true,
            "states": ["modal"]
        })];
        let typ = d
            .and_then(|m| m.get("typ"))
            .and_then(Value::as_str)
            .unwrap_or("");
        let przyciski: &[&str] = if typ == "alert" {
            &["OK"]
        } else {
            &["OK", "Anuluj"]
        };
        for nazwa in przyciski {
            let indeks = elementy.len();
            elementy.push(json!({
                "element_index": indeks,
                "parent_index": 0,
                "depth": 1,
                "role": "push button",
                "label": nazwa,
                "in_web_content": true
            }));
        }
        if typ == "prompt" {
            let wart_val = match d.and_then(|m| m.get("tekst")) {
                Some(v) if !v.is_null() => Some(v),
                _ => d.and_then(|m| m.get("domyslny")),
            };
            let wart_surowy = str_pythona(wart_val);
            let wart = przycij(&self.bez_karty(&wart_surowy), 200);
            let indeks = elementy.len();
            elementy.push(json!({
                "element_index": indeks,
                "parent_index": 0,
                "depth": 1,
                "role": "entry",
                "label": wiad,
                "in_web_content": true,
                "value": wart
            }));
        }
        elementy
    }

    pub(crate) fn get_window_state(&self, args: &Value, konfig: &Value) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        let maks = match args.get("max_elements") {
            Some(Value::Number(n)) => {
                if let Some(i) = n.as_i64() {
                    if i > 0 {
                        i as usize
                    } else {
                        MAKS_ELEMENTOW
                    }
                } else if let Some(u) = n.as_u64() {
                    if u > 0 {
                        usize::try_from(u).unwrap_or(usize::MAX)
                    } else {
                        MAKS_ELEMENTOW
                    }
                } else {
                    MAKS_ELEMENTOW
                }
            }
            _ => MAKS_ELEMENTOW,
        };
        let mut zrzut_wlaczony = !matches!(args.get("include_screenshot"), Some(Value::Bool(false)));
        let mut tresc: Vec<Value> = Vec::new();
        let (tytul_poczatkowy, url_poczatkowy) = {
            let d = okno.stan();
            (d.tytul.clone(), d.url.clone())
        };
        let mut tytul = self.bez_karty(&tytul_poczatkowy);
        let mut sc = Map::new();
        sc.insert(
            "pid".to_string(),
            match self.pid() {
                Some(p) => json!(p),
                None => Value::Null,
            },
        );
        sc.insert("window_id".to_string(), json!(okno.nr));
        sc.insert("title".to_string(), Value::String(tytul.clone()));
        sc.insert(
            "url".to_string(),
            Value::String(self.bez_karty(&url_poczatkowy)),
        );
        let dialog_val = {
            let d = okno.stan();
            d.dialog.clone()
        };
        let mut elementy: Vec<Value>;
        let mapa: Mapa;
        let mut dane: Option<String> = None;
        if let Some(dval) = dialog_val.as_ref().filter(|v| prawda_json(*v)) {
            elementy = self.migawka_dialogu(&okno);
            let mut m: Mapa = HashMap::new();
            for el in &elementy {
                let idx = el
                    .get("element_index")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                m.insert(idx, ("dialog".to_string(), idx, None));
            }
            mapa = m;
            let mut dlg = Map::new();
            dlg.insert(
                "type".to_string(),
                dval.get("typ").cloned().unwrap_or(Value::Null),
            );
            sc.insert("dialog".to_string(), Value::Object(dlg));
            zrzut_wlaczony = false;
        } else {
            if zrzut_wlaczony {
                let maks_wymiar = konfig
                    .get("max_image_dimension")
                    .and_then(Value::as_i64);
                match self.zrzut(&okno, maks_wymiar) {
                    Ok((d, szer, wys, powod)) => {
                        if d.is_none() {
                            zrzut_wlaczony = false;
                            let powod = powod
                                .filter(|s| !s.is_empty())
                                .unwrap_or_else(|| POWOD_ZRZUTU_HASLA.to_string());
                            sc.insert("screenshot_error".to_string(), Value::String(powod));
                        } else {
                            dane = d;
                            sc.insert("screenshot_width".to_string(), json!(szer));
                            sc.insert("screenshot_height".to_string(), json!(wys));
                            let skala = {
                                let d = okno.stan();
                                d.skala
                            };
                            sc.insert(
                                "screenshot_scale".to_string(),
                                json!(zaokraglij(skala, 4)),
                            );
                        }
                    }
                    Err(e) => {
                        zrzut_wlaczony = false;
                        let tekst = self.bez_karty(&e.tekst);
                        let obciety = przycij(&tekst, 80);
                        sc.insert(
                            "screenshot_error".to_string(),
                            Value::String(format!("zrzut się nie udał ({obciety})")),
                        );
                    }
                }
            }
            let (wszystkie, pelna, info) = self.elementy(&okno, true)?;
            let (tytul_nowy, url_nowy) = {
                let d = okno.stan();
                (d.tytul.clone(), d.url.clone())
            };
            tytul = self.bez_karty(&tytul_nowy);
            sc.insert("title".to_string(), Value::String(tytul.clone()));
            sc.insert(
                "url".to_string(),
                Value::String(self.bez_karty(&url_nowy)),
            );
            let nowy_stan = self.stan_z(&okno, &info);
            {
                let mut d = okno.stan();
                d.stan = Some(nowy_stan);
            }
            elementy = wszystkie.iter().take(maks).cloned().collect();
            let mut m: Mapa = HashMap::new();
            for el in &elementy {
                let idx = el
                    .get("element_index")
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                if let Some(cel) = pelna.get(&idx) {
                    m.insert(idx, cel.clone());
                }
            }
            mapa = m;
            if let Some(v) = info.get("poza") {
                sc.insert("offscreen_count".to_string(), v.clone());
            }
            if let Some(v) = info.get("zasloniete") {
                sc.insert("covered_count".to_string(), v.clone());
            }
            if Self::okno_3ds(&okno, &wszystkie, &pelna) {
                sc.insert(
                    "warning".to_string(),
                    Value::String(RADA_3DS.to_string()),
                );
                let gmail_nr = {
                    let d = okno.stan();
                    d.gmail_3ds
                };
                if let Some(nr) = gmail_nr {
                    if let Some(gmail) = self.okno(nr) {
                        let (g_wl, g_url) = {
                            let d = gmail.stan();
                            (d.wlasciciel.clone(), d.url.clone())
                        };
                        let o_wl = {
                            let d = okno.stan();
                            d.wlasciciel.clone()
                        };
                        if g_wl == o_wl && g_url.starts_with(GMAIL) {
                            sc.insert("gmail_3ds".to_string(), json!(gmail.nr));
                            let dotychczas = sc
                                .get("warning")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_string();
                            let dodatek = format!(
                                " Gmail: okno {}. Przy wyborze metody użyj komputer akcja=autoryzacja okno={} raz. Po odczycie wróć do okna {}.",
                                gmail.nr, okno.nr, okno.nr
                            );
                            sc.insert(
                                "warning".to_string(),
                                Value::String(format!("{dotychczas}{dodatek}")),
                            );
                        }
                    }
                }
            } else if wszystkie.iter().any(|el| {
                el.get("role").and_then(Value::as_str) == Some("heading")
                    && el.get("label").and_then(Value::as_str) == Some("Nieopłacony zakup")
            }) && wszystkie.iter().any(|el| {
                el.get("role").and_then(Value::as_str) == Some("paragraph")
                    && el
                        .get("label")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .contains("ponownie dostępne do zakupu")
            }) {
                sc.insert(
                    "warning".to_string(),
                    Value::String(
                        concat!(
                            "Sklep zakończył tę próbę bez opłacenia zamówienia. Nie używaj starego linku do kasy. ",
                            "To nie jest dowód odmowy banku ani braku obciążenia. Sprawdź historię transakcji ",
                            "i blokady środków. Dopiero po wykluczeniu obciążenia wróć do aktualnej oferty ",
                            "i sprawdź warunki zakupu."
                        )
                        .to_string(),
                    ),
                );
            }
            if info
                .get("nowe_niewczytane")
                .is_some_and(prawda_json)
            {
                let obecne = sc
                    .get("warning")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let nowe = py_strip(&format!(
                    "{obecne} Ramka jeszcze niewczytana. Odśwież stan przed działaniem."
                ))
                .to_string();
                sc.insert("warning".to_string(), Value::String(nowe));
            }
        }
        let wybor = {
            let d = okno.stan();
            d.wybor_wlasciciela.clone()
        };
        if let Some(wybor_val) = wybor.as_ref().filter(|v| prawda_json(*v)) {
            if let Some(t) = wybor_val.get("czas").and_then(na_f64) {
                if czas() - t < 300.0 {
                    let mut fc = Map::new();
                    fc.insert(
                        "mode".to_string(),
                        wybor_val.get("tryb").cloned().unwrap_or(Value::Null),
                    );
                    fc.insert(
                        "message".to_string(),
                        Value::String(
                            "strona czeka na wybór pliku: robi go właściciel".to_string(),
                        ),
                    );
                    sc.insert("file_chooser".to_string(), Value::Object(fc));
                }
            }
        }
        let element_count = elementy.len();
        let sid = self.rejestruj(&okno, &mut elementy, mapa)?;
        sc.insert("snapshot_id".to_string(), Value::String(sid));
        let nowe: HashSet<i64> = HashSet::new();
        let mut linie = self.linie_migawki(&tytul, &elementy, &nowe);
        sc.insert("elements".to_string(), Value::Array(elementy));
        sc.insert("element_count".to_string(), json!(element_count));
        if let Some(err) = sc.get("screenshot_error").filter(|v| prawda_json(*v)) {
            let tekst = match err {
                Value::String(s) => s.clone(),
                inne => tekst_pythona(inne),
            };
            linie.push(tekst);
        }
        tresc.push(json!({"type": "text", "text": linie.join("\n")}));
        let aktualny_dialog = {
            let d = okno.stan();
            d.dialog.as_ref().is_some_and(prawda_json)
        };
        if zrzut_wlaczony && !aktualny_dialog {
            if let Some(d) = dane.take() {
                tresc.push(json!({"type": "image", "data": d, "mimeType": "image/png"}));
            }
        }
        if let Some(w) = sc.get("warning").filter(|v| prawda_json(*v)) {
            let tekst = match w {
                Value::String(s) => s.clone(),
                inne => tekst_pythona(inne),
            };
            tresc.push(json!({"type": "text", "text": tekst}));
        }
        let mut odpowiedz = Map::new();
        odpowiedz.insert("content".to_string(), Value::Array(tresc));
        odpowiedz.insert("structuredContent".to_string(), Value::Object(sc));
        odpowiedz.insert("isError".to_string(), Value::Bool(false));
        Ok(Value::Object(odpowiedz))
    }

    pub(crate) fn okno_3ds(okno: &Okno, elementy: &[Value], mapa: &Mapa) -> bool {
        for el in elementy {
            let indeks = el
                .get("element_index")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            let cel = mapa
                .get(&indeks)
                .cloned()
                .unwrap_or_else(|| ("pasek".to_string(), 0, None));
            let rola = el.get("role").and_then(Value::as_str).unwrap_or("");
            let w_ramce = rola == "internal frame"
                || rola == "document frame"
                || (cel.0 != "pasek"
                    && cel.0 != "dialog"
                    && cel
                        .2
                        .as_ref()
                        .is_some_and(|ramka| ramka != &okno.target_id));
            if w_ramce {
                let label = tekst_lub_pusty(el.get("label"));
                if WZOR_3DS.is_match(&label) {
                    return true;
                }
            }
        }
        false
    }
}
