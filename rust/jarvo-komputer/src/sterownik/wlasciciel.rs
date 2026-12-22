use super::*;

use jarvo_rdzen::fundament::json::{float_json, wartosc_cyfry};
use jarvo_rdzen::system::{py_strip, repr_napisu};

use super::mysz::ma_dialog;
use super::podglad::podziel_url;

fn max_py(a: f64, b: f64) -> f64 {
    if b > a {
        b
    } else {
        a
    }
}

fn min_py(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}

fn int_ze_stringa(s: &str) -> Option<i128> {
    let t = py_strip(s);
    let mut iter = t.chars().peekable();
    let mut neg = false;
    match iter.peek().copied() {
        Some('+') => {
            iter.next();
        }
        Some('-') => {
            neg = true;
            iter.next();
        }
        _ => {}
    }
    let mut cyfry = String::new();
    let mut poprz_cyfra = false;
    while let Some(c) = iter.next() {
        if c == '_' {
            if !poprz_cyfra || iter.peek().copied().and_then(wartosc_cyfry).is_none() {
                return None;
            }
            poprz_cyfra = false;
        } else if let Some(d) = wartosc_cyfry(c) {
            cyfry.push(char::from_digit(d, 10)?);
            poprz_cyfra = true;
        } else {
            return None;
        }
    }
    if cyfry.is_empty() || !poprz_cyfra {
        return None;
    }
    let mut wart: i128 = 0;
    let mut przelew = false;
    for c in cyfry.chars() {
        let d = c.to_digit(10)? as i128;
        match wart.checked_mul(10).and_then(|x| x.checked_add(d)) {
            Some(n) => wart = n,
            None => {
                przelew = true;
                break;
            }
        }
    }
    if przelew {
        return Some(if neg { i128::MIN } else { i128::MAX });
    }
    Some(if neg { -wart } else { wart })
}

fn int_pythona(v: &Value) -> Result<i128, ()> {
    match v {
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i as i128)
            } else if let Some(u) = n.as_u64() {
                Ok(u as i128)
            } else if let Some(f) = n.as_f64() {
                if !f.is_finite() {
                    Err(())
                } else if f >= i128::MAX as f64 {
                    Ok(i128::MAX)
                } else if f <= i128::MIN as f64 {
                    Ok(i128::MIN)
                } else {
                    Ok(f.trunc() as i128)
                }
            } else {
                Err(())
            }
        }
        Value::String(s) => int_ze_stringa(s).ok_or(()),
        _ => Err(()),
    }
}

fn nr_okna_z_value(v: &Value) -> Option<u64> {
    let n = int_pythona(v).ok()?;
    u64::try_from(n).ok()
}

fn lista_str(v: Option<&Value>) -> Vec<String> {
    let Some(v) = v else {
        return Vec::new();
    };
    if !prawda(v) {
        return Vec::new();
    }
    match v {
        Value::Array(a) => a.iter().map(|x| tekst_py(Some(x))).collect(),
        Value::String(s) => s.chars().map(|c| c.to_string()).collect(),
        Value::Object(o) => o.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

fn nazwa_pliku(s: &str) -> String {
    for c in Path::new(s).components().rev() {
        match c {
            std::path::Component::Normal(os) => return os.to_string_lossy().into_owned(),
            std::path::Component::ParentDir => return "..".to_owned(),
            _ => return String::new(),
        }
    }
    String::new()
}

fn blad_pliku(nazwa: &str, katalog: &Path) -> Blad {
    Blad::nowy(
        "plik",
        format!(
            "pliku {} nie ma w katalogu {}",
            repr_napisu(&nazwa_pliku(nazwa)),
            katalog.display()
        ),
    )
}

impl Sterownik {
    pub(crate) fn wlasciciel_przy_oknie(&self) -> bool {
        if self.w_tle {
            return false;
        }
        for okno in self.strony() {
            if ma_dialog(&okno) {
                continue;
            }
            let w = (|| -> Wynik<Value> {
                let ctx = self.swiat(&okno, &okno.sesja, None)?;
                self.cdp_czas(
                    &okno.sesja,
                    "Runtime.evaluate",
                    json!({
                        "expression": "document.hasFocus()",
                        "contextId": ctx,
                        "returnByValue": true
                    }),
                    3.0,
                )
            })();
            match w {
                Ok(w) => {
                    if w.get("result").and_then(|r| r.get("value")) == Some(&Value::Bool(true)) {
                        return true;
                    }
                }
                Err(_) => {
                    let mut d = okno.stan();
                    d.swiaty.clear();
                }
            }
        }
        false
    }

    pub(crate) fn punkt_wlasciciela(&self, okno: &Okno, z: &Value) -> Wynik<(f64, f64)> {
        let blad = || Blad::nowy("wejscie", "x i y to ułamki klatki podglądu (0–1)");
        let fx = float_json(z.get("x").unwrap_or(&Value::Null)).map_err(|_| blad())?;
        let fy = float_json(z.get("y").unwrap_or(&Value::Null)).map_err(|_| blad())?;
        if !(0.0 <= fx && fx <= 1.0 && 0.0 <= fy && fy <= 1.0) {
            return Err(blad());
        }
        let k = {
            let podglad = zamek(&self.podglad);
            podglad
                .get("klatka")
                .filter(|v| prawda(v))
                .cloned()
                .unwrap_or_else(|| json!({}))
        };
        let (sz, wy) = if k.get("okno").and_then(jako_nr) == Some(okno.nr)
            && k.get("szer_css").map(prawda).unwrap_or(false)
            && k.get("wys_css").map(prawda).unwrap_or(false)
        {
            let sz = float_json(k.get("szer_css").unwrap_or(&Value::Null))
                .map_err(|e| Blad::nowy("wejscie", e.to_string()))?;
            let wy = float_json(k.get("wys_css").unwrap_or(&Value::Null))
                .map_err(|e| Blad::nowy("wejscie", e.to_string()))?;
            (sz, wy)
        } else {
            self.zmierz(okno)
        };
        Ok((min_py(fx * sz, sz - 1.0), min_py(fy * wy, wy - 1.0)))
    }

    pub(crate) fn plik_wlasciciela(&self, okno: &Okno, z: &Value) -> Wynik<Value> {
        let wybor = {
            let d = okno.stan();
            d.wybor_wlasciciela.clone()
        };
        let wybor = match wybor.as_ref().filter(|v| prawda(v)) {
            Some(w) => w,
            None => {
                return Err(Blad::nowy(
                    "plik",
                    "strona nie czeka na wybór pliku (kliknij najpierw pole pliku)",
                ))
            }
        };
        let ma_wezel = wybor.get("wezel").map(prawda).unwrap_or(false);
        let nieaktualny = match wybor.get("czas").and_then(Value::as_f64) {
            Some(c) => czas() - c > 300.0,
            None => true,
        };
        if !ma_wezel || nieaktualny {
            return Err(Blad::nowy(
                "plik",
                "strona nie czeka na wybór pliku (kliknij najpierw pole pliku)",
            ));
        }
        let nazwy = match z.get("pliki") {
            Some(Value::Array(a)) if !a.is_empty() && a.len() <= MAKS_PLIKOW => a,
            _ => {
                return Err(Blad::nowy(
                    "plik",
                    format!(
                        "pliki: lista od 1 do {MAKS_PLIKOW} nazw z katalogu {}",
                        self.wysylane.display()
                    ),
                ))
            }
        };
        if wybor.get("tryb").and_then(Value::as_str) != Some("selectMultiple") && nazwy.len() > 1 {
            return Err(Blad::nowy("plik", "to pole przyjmuje jeden plik"));
        }
        let baza = std::fs::canonicalize(&self.wysylane).unwrap_or_else(|_| self.wysylane.clone());
        let mut sciezki: Vec<String> = Vec::new();
        for n in nazwy {
            let nazwa = tekst_py(Some(n));
            let kandydat = baza.join(&nazwa);
            let p = match std::fs::canonicalize(&kandydat) {
                Ok(p) => p,
                Err(_) => return Err(blad_pliku(&nazwa, &self.wysylane)),
            };
            if !p.parents().any(|a| a == baza.as_path()) || !p.is_file() {
                return Err(blad_pliku(&nazwa, &self.wysylane));
            }
            sciezki.push(p.to_string_lossy().into_owned());
        }
        let backend = wybor.get("wezel").cloned().unwrap_or(Value::Null);
        let sesja_wyboru = wybor
            .get("sesja")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let sesja = sesja_wyboru.unwrap_or(okno.sesja.as_str());
        self.cdp(
            sesja,
            "DOM.setFileInputFiles",
            json!({"files": sciezki, "backendNodeId": backend}),
        )?;
        {
            let mut d = okno.stan();
            d.wybor_wlasciciela = None;
        }
        Ok(json!({"ok": true, "pliki": sciezki.len()}))
    }

    pub(crate) fn wejscie_wlasciciela(&self, z: &Value) -> Wynik<Value> {
        let pusty = json!({});
        let z = if z.is_object() { z } else { &pusty };
        let typ = tekst_lub_pusty(z.get("typ"));
        let wynik = (|| -> Wynik<Value> {
            if typ == "okno" {
                let okno = z
                    .get("okno")
                    .and_then(nr_okna_z_value)
                    .and_then(|nr| self.okno(nr));
                let Some(okno) = okno else {
                    return Ok(json!({"ok": false, "blad": "nie ma takiej karty"}));
                };
                self.aktywuj(&okno, true);
                return Ok(json!({"ok": true, "aktywne": okno.nr}));
            }
            let okno = match self.aktywne_okno(None).and_then(|nr| self.okno(nr)) {
                Some(o) => o,
                None => {
                    return Ok(json!({"ok": false, "blad": "przeglądarka nie ma otwartej karty"}));
                }
            };
            self.zwieksz_statystyke("wejscie_wlasciciela");
            if typ == "dialog" {
                let dialog = {
                    let d = okno.stan();
                    d.dialog.clone()
                };
                let Some(dialog_val) = dialog.as_ref().filter(|v| prawda(v)) else {
                    return Ok(json!({"ok": false, "blad": "nie ma otwartego okna JavaScript"}));
                };
                if dialog_val.get("typ").and_then(Value::as_str) == Some("prompt")
                    && z.get("tekst").map(|v| !v.is_null()).unwrap_or(false)
                {
                    let tekst = przyciety(&tekst_py(z.get("tekst")), MAKS_TEKST_WLASCICIELA);
                    let mut d = okno.stan();
                    if let Some(obj) = d.dialog.as_mut().and_then(Value::as_object_mut) {
                        obj.insert("tekst".to_owned(), Value::String(tekst));
                    }
                }
                let przyjmij = z.get("ok").map(prawda).unwrap_or(false);
                self.obsluz_dialog(&okno, przyjmij)?;
                return Ok(json!({"ok": true}));
            }
            if typ == "plik" {
                return self.plik_wlasciciela(&okno, z);
            }
            let dialog = {
                let d = okno.stan();
                d.dialog.clone()
            };
            if let Some(d) = dialog.as_ref().filter(|v| prawda(v)) {
                return Ok(json!({
                    "ok": false,
                    "blad": "strona czeka na odpowiedź w oknie JavaScript (typ: dialog)",
                    "dialog": {
                        "typ": d.get("typ").cloned().unwrap_or(Value::Null),
                        "wiadomosc": d.get("wiadomosc").cloned().unwrap_or(Value::Null)
                    }
                }));
            }
            {
                let mut d = okno.stan();
                d.pasek = None;
            }
            if typ == "adres" {
                let url = py_strip(&tekst_lub_pusty(z.get("url"))).to_owned();
                let (scheme, netloc) = podziel_url(&url);
                if !(scheme == "http" || scheme == "https") || netloc.is_empty() {
                    return Ok(json!({"ok": false, "blad": "adres tylko http:// albo https://"}));
                }
                self.cdp_czas(&okno.sesja, "Page.navigate", json!({"url": &url}), 15.0)?;
                return Ok(json!({"ok": true}));
            }
            if typ == "wstecz" || typ == "dalej" {
                let h = self.cdp(&okno.sesja, "Page.getNavigationHistory", json!({}))?;
                let biezacy: i128 = h
                    .get("currentIndex")
                    .map(|v| int_pythona(v).unwrap_or(0))
                    .unwrap_or(0);
                let i: i128 = biezacy + if typ == "wstecz" { -1 } else { 1 };
                let wpisy = h
                    .get("entries")
                    .filter(|v| prawda(v))
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                if i < 0 || i >= wpisy.len() as i128 {
                    return Ok(json!({"ok": false, "blad": "nie ma dokąd przejść"}));
                }
                let entry_id = wpisy[i as usize]
                    .get("id")
                    .cloned()
                    .unwrap_or(Value::Null);
                self.cdp(
                    &okno.sesja,
                    "Page.navigateToHistoryEntry",
                    json!({"entryId": entry_id}),
                )?;
                return Ok(json!({"ok": true}));
            }
            if typ == "odswiez" {
                self.cdp(&okno.sesja, "Page.reload", json!({}))?;
                return Ok(json!({"ok": true}));
            }
            if typ == "klik" || typ == "mysz" {
                let (x, y) = self.punkt_wlasciciela(&okno, z)?;
                let przycisk = tekst_lub(z.get("przycisk"), "left");
                if !matches!(przycisk.as_str(), "left" | "right" | "middle") {
                    return Ok(json!({"ok": false, "blad": "przycisk: left, right albo middle"}));
                }
                let mody = self.mody(z.get("modyfikatory"));
                if typ == "klik" {
                    let ile = match z.get("klikniecia") {
                        Some(v) if prawda(v) => match int_pythona(v) {
                            Ok(n) => n.clamp(1, 3) as i64,
                            Err(()) => 1,
                        },
                        _ => 1,
                    };
                    self.mysz(&okno, x, y, &przycisk, ile, mody, None)?;
                } else {
                    let zdarzenie = tekst_lub(z.get("zdarzenie"), "mouseMoved");
                    if !matches!(
                        zdarzenie.as_str(),
                        "mouseMoved" | "mousePressed" | "mouseReleased"
                    ) {
                        return Ok(json!({
                            "ok": false,
                            "blad": "zdarzenie: mouseMoved, mousePressed albo mouseReleased"
                        }));
                    }
                    let maska: i64 = match przycisk.as_str() {
                        "left" => 1,
                        "right" => 2,
                        "middle" => 4,
                        _ => 1,
                    };
                    let wcisniety = z.get("wcisniety").map(prawda).unwrap_or(false)
                        || zdarzenie == "mousePressed";
                    let mut params = Map::new();
                    params.insert("type".to_owned(), Value::String(zdarzenie.clone()));
                    params.insert("x".to_owned(), json!(x));
                    params.insert("y".to_owned(), json!(y));
                    params.insert("modifiers".to_owned(), json!(mody));
                    params.insert(
                        "buttons".to_owned(),
                        json!(if wcisniety { maska } else { 0 }),
                    );
                    if zdarzenie != "mouseMoved" {
                        params.insert("button".to_owned(), Value::String(przycisk.clone()));
                        params.insert("clickCount".to_owned(), json!(1));
                    }
                    self.wejscie(
                        &okno,
                        "Input.dispatchMouseEvent",
                        Value::Object(params),
                        None,
                    )?;
                }
                return Ok(json!({"ok": true}));
            }
            if typ == "kolko" {
                let (x, y) = self.punkt_wlasciciela(&okno, z)?;
                let dx_val = z
                    .get("dx")
                    .filter(|v| prawda(v))
                    .cloned()
                    .unwrap_or_else(|| json!(0));
                let dy_val = z
                    .get("dy")
                    .filter(|v| prawda(v))
                    .cloned()
                    .unwrap_or_else(|| json!(0));
                let (dx, dy) = match (float_json(&dx_val), float_json(&dy_val)) {
                    (Ok(dx), Ok(dy)) => (dx, dy),
                    _ => return Ok(json!({"ok": false, "blad": "dx i dy w pikselach"})),
                };
                let delta_x = max_py(-5000.0, min_py(5000.0, dx));
                let delta_y = max_py(-5000.0, min_py(5000.0, dy));
                self.wejscie(
                    &okno,
                    "Input.dispatchMouseEvent",
                    json!({
                        "type": "mouseWheel",
                        "x": x,
                        "y": y,
                        "deltaX": delta_x,
                        "deltaY": delta_y
                    }),
                    None,
                )?;
                return Ok(json!({"ok": true}));
            }
            if typ == "klawisz" {
                let nazwa = tekst_lub_pusty(z.get("klawisz"));
                let mody = lista_str(z.get("modyfikatory"));
                self.klawisz(&okno, &nazwa, &mody)?;
                return Ok(json!({"ok": true}));
            }
            if typ == "tekst" {
                let tekst =
                    przyciety(&tekst_lub_pusty(z.get("tekst")), MAKS_TEKST_WLASCICIELA);
                if !tekst.is_empty() {
                    self.wejscie(&okno, "Input.insertText", json!({"text": &tekst}), None)?;
                }
                return Ok(json!({"ok": true, "znaki": tekst.chars().count()}));
            }
            Ok(json!({
                "ok": false,
                "blad": "typ: klik, mysz, kolko, klawisz, tekst, adres, wstecz, dalej, odswiez, okno, dialog albo plik"
            }))
        })();
        match wynik {
            Ok(v) => Ok(v),
            Err(e) => Ok(json!({"ok": false, "blad": e.tekst})),
        }
    }
}
