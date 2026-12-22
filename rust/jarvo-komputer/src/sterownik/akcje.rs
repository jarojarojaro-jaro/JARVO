use super::*;

use std::sync::LazyLock;

use jarvo_rdzen::fundament::json::{tekst_pythona, wartosc_cyfry};
use jarvo_rdzen::system::{py_split, py_strip};
use regex::Regex;

use super::mysz::{los_uniform, ma_dialog, sen};

static WZOR_ADRESU: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:localhost|\[[0-9a-f:]+\]|[^\s/?#]+\.[^\s/?#]+)(?::\d+)?(?:[/?#].*)?$",
    )
    .expect("wzór adresu z paska")
});

fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(v) if prawda(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn str_or_default(v: Option<&Value>, domyslny: &str) -> String {
    let s = str_or_empty(v);
    if s.is_empty() {
        domyslny.to_owned()
    } else {
        s
    }
}

fn str_wartosci(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".to_owned(),
        Some(v) => tekst_pythona(v),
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
            if !poprz_cyfra
                || iter
                    .peek()
                    .copied()
                    .and_then(wartosc_cyfry)
                    .is_none()
            {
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

fn liczba_z_zakresu(v: Option<&Value>, domyslna: i64, min: i64, max: i64) -> i64 {
    let n = match v {
        Some(v) if prawda(v) => match int_pythona(v) {
            Ok(n) => n,
            Err(()) => return domyslna,
        },
        _ => domyslna as i128,
    };
    if n < min as i128 {
        min
    } else if n > max as i128 {
        max
    } else {
        n as i64
    }
}

fn ma_cel_lub_punkt(args: &Value) -> bool {
    let token = args.get("element_token").map(prawda).unwrap_or(false);
    let indeks = args
        .get("element_index")
        .map(|v| !v.is_null())
        .unwrap_or(false);
    let x = args.get("x").map(|v| !v.is_null()).unwrap_or(false);
    let y = args.get("y").map(|v| !v.is_null()).unwrap_or(false);
    token || indeks || (x && y)
}

fn zamien_nowe_linie_na_spacje(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len());
    let mut w_nowej = false;
    for c in s.chars() {
        if c == '\r' || c == '\n' {
            if !w_nowej {
                wynik.push(' ');
                w_nowej = true;
            }
        } else {
            wynik.push(c);
            w_nowej = false;
        }
    }
    wynik
}

fn podziel_linie(tekst: &str) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut start = 0usize;
    let mut iter = tekst.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        if c == '\r' {
            let mut koniec = i + 1;
            let nast = iter.peek().copied();
            if let Some((j, '\n')) = nast {
                iter.next();
                koniec = j + 1;
            }
            wynik.push(tekst[start..i].to_owned());
            wynik.push(tekst[i..koniec].to_owned());
            start = koniec;
        } else if c == '\n' {
            let koniec = i + 1;
            wynik.push(tekst[start..i].to_owned());
            wynik.push(tekst[i..koniec].to_owned());
            start = koniec;
        }
    }
    wynik.push(tekst[start..].to_owned());
    wynik
}

fn quote_plus(s: &str) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut wynik = String::with_capacity(s.len());
    for z in s.chars() {
        if z.is_ascii_alphanumeric() || matches!(z, '_' | '.' | '-' | '~') {
            wynik.push(z);
        } else if z == ' ' {
            wynik.push('+');
        } else {
            let mut bufor = [0u8; 4];
            for b in z.encode_utf8(&mut bufor).as_bytes() {
                let b = *b;
                wynik.push('%');
                wynik.push(HEX[(b >> 4) as usize] as char);
                wynik.push(HEX[(b & 0x0f) as usize] as char);
            }
        }
    }
    wynik
}

fn litera_schematu(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c, 'İ' | 'ı' | 'ſ' | 'K')
}

fn podziel_schemat(url: &str) -> Option<(&str, &str)> {
    let mut iter = url.char_indices();
    let (_, pierwszy) = iter.next()?;
    if !litera_schematu(pierwszy) {
        return None;
    }
    for (i, c) in iter {
        if c == ':' {
            return Some((&url[..i], &url[i + 1..]));
        }
        if !(litera_schematu(c) || c.is_ascii_digit() || matches!(c, '+' | '.' | '-')) {
            return None;
        }
    }
    None
}

fn schemat_z_paska(t: &str) -> Option<(&str, &str)> {
    let (schemat, po) = podziel_schemat(t)?;
    if let Some(c) = po.chars().next() {
        if wartosc_cyfry(c).is_some() {
            return None;
        }
    }
    Some((schemat, po))
}

fn netloc_z_url(url: &str) -> String {
    let reszta = match podziel_schemat(url) {
        Some((_, r)) => r,
        None => url,
    };
    if let Some(po) = reszta.strip_prefix("//") {
        let koniec = po.find(['/', '?', '#']).unwrap_or(po.len());
        po[..koniec].to_owned()
    } else {
        String::new()
    }
}

pub(crate) fn adres_z_paska(tekst: &str) -> Option<String> {
    let t = py_split(tekst).collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        return None;
    }
    if let Some((schemat, _)) = schemat_z_paska(&t) {
        let http = schemat.eq_ignore_ascii_case("http") || schemat.eq_ignore_ascii_case("https");
        if http && !netloc_z_url(&t).is_empty() {
            return Some(t);
        }
        return None;
    }
    if !t.contains(' ') && WZOR_ADRESU.is_match(&t) {
        return Some(format!("https://{t}"));
    }
    Some(format!("{WYSZUKIWARKA}{}", quote_plus(&t)))
}

impl Sterownik {
    pub(crate) fn pisz_w_pasek(
        &self,
        okno: &Okno,
        tekst: &str,
        delivery: &str,
    ) -> Wynik<Value> {
        let enter = tekst.ends_with('\n') || tekst.ends_with('\r');
        let dodatek =
            zamien_nowe_linie_na_spacje(tekst.trim_end_matches(|c| c == '\r' || c == '\n'));
        {
            let mut d = okno.stan();
            let obecny = d.pasek.clone().unwrap_or_default();
            d.pasek = Some(format!("{obecny}{dodatek}"));
        }
        if enter {
            return self.przejdz_z_paska(okno, delivery);
        }
        Ok(wynik(
            format!(
                "pasek adresu: wpisano {} znaków",
                tekst.chars().count()
            ),
            json!({"effect": "confirmed", "path": "cdp", "delivery": delivery}),
        ))
    }

    pub(crate) fn przejdz_z_paska(&self, okno: &Okno, delivery: &str) -> Wynik<Value> {
        let pasek = {
            let d = okno.stan();
            d.pasek.clone().unwrap_or_default()
        };
        let url = adres_z_paska(&pasek);
        {
            let mut d = okno.stan();
            d.pasek = None;
        }
        let Some(url) = url else {
            return Ok(blad(
                "adres",
                "pasek adresu przyjmuje adresy http:// i https:// (albo tekst do wyszukania)",
                json!({}),
            ));
        };
        self.przed(okno);
        self.cdp_czas(&okno.sesja, "Page.navigate", json!({"url": &url}), 15.0)?;
        let netloc = netloc_z_url(&url);
        self.po_dzialaniu(
            okno,
            &format!("przejście pod {netloc}"),
            delivery,
            json!({}),
        )
    }

    pub(crate) fn klawisz_w_pasku(
        &self,
        okno: &Okno,
        klawisz: &str,
        mody: &[String],
        delivery: &str,
    ) -> Wynik<Value> {
        let k = py_strip(klawisz).to_lowercase();
        let skrot: Vec<String> = mody
            .iter()
            .map(|m| py_strip(m).to_lowercase())
            .collect();
        let ma = |grupa: &[&str]| {
            skrot
                .iter()
                .any(|m| grupa.iter().any(|g| *g == m.as_str()))
        };
        if matches!(
            k.as_str(),
            "return" | "enter" | "kp_enter" | "iso_enter"
        ) {
            return self.przejdz_z_paska(okno, delivery);
        }
        if matches!(k.as_str(), "escape" | "esc" | "tab") {
            {
                let mut d = okno.stan();
                d.pasek = None;
            }
            return Ok(wynik(
                "pasek adresu: fokus wrócił do strony",
                json!({"effect": "confirmed", "path": "cdp", "delivery": delivery}),
            ));
        }
        if k == "backspace" {
            let mut d = okno.stan();
            let mut s = d.pasek.clone().unwrap_or_default();
            s.pop();
            d.pasek = Some(s);
        } else if k == "a"
            && ma(&["ctrl", "control", "cmd", "command", "meta", "super"])
        {
            let mut d = okno.stan();
            d.pasek = Some(String::new());
        } else if klawisz.chars().count() == 1
            && !skrot.iter().any(|m| m.as_str() != "shift")
        {
            let mut d = okno.stan();
            let mut s = d.pasek.clone().unwrap_or_default();
            s.push_str(klawisz);
            d.pasek = Some(s);
        } else {
            return Ok(blad(
                "klawisz",
                "w pasku adresu: tekst, Backspace, Ctrl+A, Enter (przejście) albo Escape",
                json!({}),
            ));
        }
        Ok(wynik(
            format!("pasek adresu: klawisz {klawisz}"),
            json!({"effect": "confirmed", "path": "cdp", "delivery": delivery}),
        ))
    }

    pub(crate) fn click(&self, args: &Value, nazwa: &str) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        let (mut x, mut y, el) = self.punkt_celu(&okno, args, nazwa, true)?;
        if let Some(cel) = el.as_ref().filter(|c| c.0.as_str() == "dialog") {
            let opis = self.opis_dialogu(&okno, cel.1).unwrap_or(Value::Null);
            if opis.get("rola").and_then(Value::as_str) != Some("push button") {
                return Ok(blad(
                    "cel",
                    "w oknie JavaScript klikasz OK albo Anuluj",
                    json!({}),
                ));
            }
            let przyjmij = opis.get("nazwa").and_then(Value::as_str) == Some("OK");
            return self.obsluz_dialog(&okno, przyjmij);
        }
        let delivery = str_or_default(args.get("delivery_mode"), "background");
        if el.as_ref().is_some_and(|c| c.0.as_str() == "pasek") {
            {
                let mut d = okno.stan();
                d.pasek = Some(String::new());
            }
            return Ok(wynik(
                "pasek adresu: fokus (wpisz adres i naciśnij Enter)",
                json!({"effect": "confirmed", "path": "cdp", "delivery": &delivery}),
            ));
        }
        let przycisk = if nazwa == "right_click" {
            "right".to_owned()
        } else {
            str_or_default(args.get("button"), "left").to_lowercase()
        };
        if !matches!(przycisk.as_str(), "left" | "right" | "middle") {
            return Ok(blad(
                "button",
                "button: left, right albo middle",
                json!({}),
            ));
        }
        let ile: i64 = if nazwa == "double_click" {
            2
        } else {
            liczba_z_zakresu(args.get("count"), 1, 1, 3)
        };
        {
            let mut d = okno.stan();
            d.pasek = None;
        }
        let wybor = args
            .get("modifier")
            .filter(|v| prawda(v))
            .or_else(|| args.get("modifiers"));
        let mody = self.mody(wybor);
        let (nx, ny) = self.dojedz(&okno, el.as_ref(), x, y)?;
        x = nx;
        y = ny;
        self.mysz(&okno, x, y, &przycisk, ile, mody, el.as_ref())?;
        let tekst = format!(
            "{nazwa} ({przycisk}) w {},{}",
            round_py(x),
            round_py(y)
        );
        self.po_dzialaniu(&okno, &tekst, &delivery, json!({}))
    }

    pub(crate) fn drag(&self, args: &Value) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        let ma_from = args
            .get("from_element")
            .map(|v| !v.is_null())
            .unwrap_or(false);
        let (args_a, args_b) = if ma_from {
            (
                json!({
                    "snapshot_id": args.get("snapshot_id").cloned().unwrap_or(Value::Null),
                    "element_index": args.get("from_element").cloned().unwrap_or(Value::Null)
                }),
                json!({
                    "snapshot_id": args.get("snapshot_id").cloned().unwrap_or(Value::Null),
                    "element_index": args.get("to_element").cloned().unwrap_or(Value::Null)
                }),
            )
        } else {
            (
                json!({
                    "x": args.get("from_x").cloned().unwrap_or(Value::Null),
                    "y": args.get("from_y").cloned().unwrap_or(Value::Null)
                }),
                json!({
                    "x": args.get("to_x").cloned().unwrap_or(Value::Null),
                    "y": args.get("to_y").cloned().unwrap_or(Value::Null)
                }),
            )
        };
        let a = self.punkt_celu(&okno, &args_a, "drag", true)?;
        let b = self.punkt_celu(&okno, &args_b, "drag", false)?;
        self.przewiniecie_stanu(&okno);
        let mody = self.mody(args.get("modifier"));
        {
            let mut d = okno.stan();
            d.pasek = None;
        }
        self.najedz(&okno, a.0, a.1, mody, false)?;
        sen(los_uniform(0.04, 0.09));
        self.wejscie(
            &okno,
            "Input.dispatchMouseEvent",
            json!({
                "type": "mousePressed",
                "x": a.0,
                "y": a.1,
                "button": "left",
                "buttons": 1,
                "clickCount": 1,
                "modifiers": mody
            }),
            None,
        )?;
        self.najedz(&okno, b.0, b.1, mody, true)?;
        sen(los_uniform(0.04, 0.09));
        self.wejscie(
            &okno,
            "Input.dispatchMouseEvent",
            json!({
                "type": "mouseReleased",
                "x": b.0,
                "y": b.1,
                "button": "left",
                "buttons": 0,
                "clickCount": 1,
                "modifiers": mody
            }),
            None,
        )?;
        let delivery = str_or_default(args.get("delivery_mode"), "background");
        self.po_dzialaniu(&okno, "przeciągnięcie", &delivery, json!({}))
    }

    pub(crate) fn scroll(&self, args: &Value) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        let ma_cel = args
            .get("element_token")
            .map(prawda)
            .unwrap_or(false)
            || args
                .get("element_index")
                .map(|v| !v.is_null())
                .unwrap_or(false)
            || (args.get("x").map(|v| !v.is_null()).unwrap_or(false)
                && args.get("y").map(|v| !v.is_null()).unwrap_or(false));
        let (x, y) = if ma_cel {
            let (x, y, _) = self.punkt_celu(&okno, args, "scroll", true)?;
            (x, y)
        } else {
            let (sz, wy) = {
                let d = okno.stan();
                d.rozmiar
            };
            self.przed(&okno);
            (sz / 2.0, wy / 2.0)
        };
        let ile = liczba_z_zakresu(args.get("amount"), 3, 1, 50);
        let kierunek = str_or_default(args.get("direction"), "down").to_lowercase();
        let (dx, dy): (i64, i64) = match kierunek.as_str() {
            "down" => (0, 1),
            "up" => (0, -1),
            "right" => (1, 0),
            "left" => (-1, 0),
            _ => (0, 1),
        };
        self.najedz(&okno, x, y, 0, false)?;
        let mody = self.mody(args.get("modifier"));
        self.wejscie(
            &okno,
            "Input.dispatchMouseEvent",
            json!({
                "type": "mouseWheel",
                "x": x,
                "y": y,
                "deltaX": dx * ile * 100,
                "deltaY": dy * ile * 100,
                "modifiers": mody
            }),
            None,
        )?;
        let delivery = str_or_default(args.get("delivery_mode"), "background");
        self.po_dzialaniu(
            &okno,
            &format!("przewinięcie {kierunek} ×{ile}"),
            &delivery,
            json!({}),
        )
    }

    pub(crate) fn wartosc_fokusu(&self, okno: &Okno) -> Option<String> {
        let Ok(Some(el)) = self.element_fokusu(okno) else {
            return None;
        };
        let obiekt = self
            .obiekt(okno, &el.0, el.1, el.2.as_deref())
            .ok()?;
        match self.js(&el.0, &obiekt, JS_WARTOSC_FOKUSU, &[], true) {
            Ok(Value::String(s)) => Some(s),
            _ => None,
        }
    }

    pub(crate) fn type_text(&self, args: &Value) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        let tekst = str_or_empty(args.get("text"));
        let dialog = {
            let d = okno.stan();
            d.dialog.clone()
        };
        if let Some(d) = dialog.as_ref().filter(|v| prawda(v)) {
            let typ_prompt = d.get("typ").and_then(Value::as_str) == Some("prompt");
            if !typ_prompt {
                return Ok(blad(
                    "cel",
                    "okno JavaScript nie ma pola tekstu: kliknij OK albo Anuluj",
                    json!({}),
                ));
            }
            let obecny = str_or_empty(d.get("tekst"));
            let nowy = format!(
                "{obecny}{}",
                tekst.trim_end_matches(|c| c == '\r' || c == '\n')
            );
            {
                let mut dane = okno.stan();
                if let Some(Value::Object(mapa)) = dane.dialog.as_mut() {
                    mapa.insert("tekst".to_owned(), Value::String(nowy));
                }
            }
            if tekst.ends_with('\n') || tekst.ends_with('\r') {
                return self.obsluz_dialog(&okno, true);
            }
            return Ok(wynik(
                "tekst wpisany w okno JavaScript",
                json!({"effect": "confirmed", "path": "cdp"}),
            ));
        }
        let delivery = str_or_default(args.get("delivery_mode"), "background");
        if ma_cel_lub_punkt(args) {
            let (x, y, el) = self.punkt_celu(&okno, args, "type_text", true)?;
            if el.as_ref().is_some_and(|c| c.0.as_str() == "pasek") {
                {
                    let mut d = okno.stan();
                    d.pasek = Some(String::new());
                }
                return self.pisz_w_pasek(&okno, &tekst, &delivery);
            }
            {
                let mut d = okno.stan();
                d.pasek = None;
            }
            let (x, y) = self.dojedz(&okno, el.as_ref(), x, y)?;
            self.mysz(&okno, x, y, "left", 1, 0, el.as_ref())?;
            if !tekst.is_empty() && el.is_some() {
                self.fokus_po_kliknieciu(&okno, el.as_ref().unwrap(), x, y)?;
            } else if !tekst.is_empty() {
                let trafienie = self.trafienie(&okno, x, y);
                self.sprawdz_fokus_w(&okno, trafienie.as_ref())?;
            }
        } else {
            let pasek_brak = {
                let d = okno.stan();
                d.pasek.is_none()
            };
            if pasek_brak {
                self.przed(&okno);
            }
            if !tekst.is_empty() {
                self.sprawdz_fokus(&okno)?;
                let pasek_jest = {
                    let d = okno.stan();
                    d.pasek.is_some()
                };
                if pasek_jest {
                    return self.pisz_w_pasek(&okno, &tekst, &delivery);
                }
            }
        }
        let linie = podziel_linie(&tekst);
        for czesc in &linie {
            let c = czesc.as_str();
            if c == "\r\n" || c == "\n" || c == "\r" {
                self.klawisz(&okno, "Return", &[])?;
                if ma_dialog(&okno) {
                    break;
                }
            } else if !c.is_empty() {
                self.wejscie(
                    &okno,
                    "Input.insertText",
                    json!({"text": czesc}),
                    None,
                )?;
            }
        }
        let ostatni = linie
            .iter()
            .rev()
            .find(|c| !c.is_empty() && !matches!(c.as_str(), "\r\n" | "\n" | "\r"))
            .cloned()
            .unwrap_or_default();
        let wartosc = if !ostatni.is_empty() && !ma_dialog(&okno) {
            self.wartosc_fokusu(&okno)
        } else {
            None
        };
        let potwierdzone = match wartosc.as_deref() {
            Some(w) => !ostatni.is_empty() && w.contains(ostatni.as_str()),
            None => false,
        };
        let liczba_znakow = tekst.chars().count();
        let mut wynik = self.po_dzialaniu(
            &okno,
            &format!("wpisano {liczba_znakow} znaków"),
            &delivery,
            json!({}),
        )?;
        if potwierdzone && !wynik.get("isError").map(prawda).unwrap_or(false) {
            let efekt = wynik
                .get("structuredContent")
                .and_then(|s| s.get("effect"))
                .and_then(Value::as_str)
                == Some("confirmed");
            if !efekt {
                let nowy =
                    format!("wpisano {liczba_znakow} znaków; wartość pola sprawdzona");
                if let Some(sc) = wynik
                    .get_mut("structuredContent")
                    .and_then(Value::as_object_mut)
                {
                    sc.insert("message".to_owned(), Value::String(nowy.clone()));
                }
                if let Some(Value::Array(arr)) = wynik.get_mut("content") {
                    if let Some(Value::Object(el)) = arr.get_mut(0) {
                        el.insert("text".to_owned(), Value::String(nowy));
                    }
                }
            }
            if let Some(sc) = wynik
                .get_mut("structuredContent")
                .and_then(Value::as_object_mut)
            {
                sc.insert("effect".to_owned(), Value::String("confirmed".to_owned()));
            }
        }
        Ok(wynik)
    }

    pub(crate) fn set_value(&self, args: &Value) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        let (_, _, el) = self.punkt_celu(&okno, args, "set_value", false)?;
        let wartosc = str_or_empty(args.get("value"));
        if el
            .as_ref()
            .is_some_and(|c| c.0.as_str() == "pasek")
        {
            let nowa = zamien_nowe_linie_na_spacje(&wartosc);
            {
                let mut d = okno.stan();
                d.pasek = Some(nowa);
            }
            return Ok(wynik(
                "pasek adresu: adres wpisany (Enter przechodzi)",
                json!({"effect": "confirmed", "path": "cdp"}),
            ));
        }
        if el.is_none()
            || el
                .as_ref()
                .is_some_and(|c| c.0.as_str() == "dialog")
        {
            return Ok(blad(
                "cel",
                "set_value wymaga elementu strony (element_token)",
                json!({}),
            ));
        }
        let cel = el.unwrap();
        let argumenty = [Value::String(wartosc)];
        let wynik_js = (|| -> Wynik<Value> {
            let obiekt = self.obiekt(&okno, &cel.0, cel.1, cel.2.as_deref())?;
            self.js(&cel.0, &obiekt, JS_WARTOSC, &argumenty, true)
        })();
        let wynik = match wynik_js {
            Ok(v) => v,
            Err(e) => {
                if e.kod == "cdp" || e.kod == "przegladarka" {
                    return Err(e);
                }
                return Ok(blad(e.kod.as_str(), e.tekst.as_str(), json!({})));
            }
        };
        let wynik = if prawda(&wynik) {
            wynik
        } else {
            Value::Object(Map::new())
        };
        let ok = wynik.get("ok").map(prawda).unwrap_or(false);
        if !ok {
            let powod = str_or_default(wynik.get("powod"), "nie udało się");
            return Ok(blad(
                "set_value",
                format!("set_value: {powod}"),
                json!({}),
            ));
        }
        Ok(wynik(
            format!(
                "wartość ustawiona: {}",
                str_wartosci(wynik.get("wartosc"))
            ),
            json!({"effect": "confirmed", "path": "cdp"}),
        ))
    }
}
