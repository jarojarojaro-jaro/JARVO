use super::*;

use std::sync::LazyLock;

use jarvo_fundament::json::{tekst_pythona, wartosc_cyfry};
use jarvo_fundament::system::{py_split, py_strip};
use regex::Regex;

use super::mysz::{los_uniform, ma_dialog, sen};

static WZOR_ADRESU: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:localhost|\[[0-9a-f:]+\]|[^\s/?#]+\.[^\s/?#]+)(?::\d+)?(?:[/?#].*)?$")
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
    if s.is_empty() { domyslny.to_owned() } else { s }
}

pub(crate) fn str_wartosci(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".to_owned(),
        Some(v) => tekst_pythona(v),
    }
}

pub(crate) fn int_ze_stringa(s: &str) -> Option<i128> {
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
        } else {
            let d = wartosc_cyfry(c)?;
            cyfry.push(char::from_digit(d, 10)?);
            poprz_cyfra = true;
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

pub(crate) fn int_pythona(v: &Value) -> Result<i128, ()> {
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
    let indeks = args.get("element_index").map(|v| !v.is_null()).unwrap_or(false);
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
    if let Some(c) = po.chars().next()
        && wartosc_cyfry(c).is_some()
    {
        return None;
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
    pub(crate) fn pisz_w_pasek(&self, okno: &Okno, tekst: &str, delivery: &str) -> Wynik<Value> {
        let enter = tekst.ends_with('\n') || tekst.ends_with('\r');
        let dodatek = zamien_nowe_linie_na_spacje(tekst.trim_end_matches(['\r', '\n']));
        {
            let mut d = okno.stan();
            let obecny = d.pasek.clone().unwrap_or_default();
            d.pasek = Some(format!("{obecny}{dodatek}"));
        }
        if enter {
            return self.przejdz_z_paska(okno, delivery);
        }
        Ok(wynik(
            format!("pasek adresu: wpisano {} znaków", tekst.chars().count()),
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
        self.po_dzialaniu(okno, &format!("przejście pod {netloc}"), delivery, json!({}))
    }

    pub(crate) fn klawisz_w_pasku(&self, okno: &Okno, klawisz: &str, mody: &[String], delivery: &str) -> Wynik<Value> {
        let k = py_strip(klawisz).to_lowercase();
        let skrot: Vec<String> = mody.iter().map(|m| py_strip(m).to_lowercase()).collect();
        let ma = |grupa: &[&str]| skrot.iter().any(|m| grupa.contains(&m.as_str()));
        if matches!(k.as_str(), "return" | "enter" | "kp_enter" | "iso_enter") {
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
        } else if k == "a" && ma(&["ctrl", "control", "cmd", "command", "meta", "super"]) {
            let mut d = okno.stan();
            d.pasek = Some(String::new());
        } else if klawisz.chars().count() == 1 && !skrot.iter().any(|m| m.as_str() != "shift") {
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
                return Ok(blad("cel", "w oknie JavaScript klikasz OK albo Anuluj", json!({})));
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
            return Ok(blad("button", "button: left, right albo middle", json!({})));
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
        let stan_przed = if przycisk == "left" && ile == 1 {
            self.stan_do_dowodu(&okno, el.as_ref())
        } else {
            None
        };
        self.mysz(&okno, x, y, &przycisk, ile, mody, el.as_ref())?;
        let tekst = format!("{nazwa} ({przycisk}) w {},{}", round_py(x), round_py(y));
        let wynik = self.po_dzialaniu(&okno, &tekst, &delivery, json!({}))?;
        let dowod = self.dowod_stanu(&okno, el.as_ref(), stan_przed);
        Ok(self.z_dowodem(wynik, &tekst, dowod))
    }

    pub(crate) fn drag(&self, args: &Value) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        let ma_from = args.get("from_element").map(|v| !v.is_null()).unwrap_or(false);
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
        let ma_cel = args.get("element_token").map(prawda).unwrap_or(false)
            || args.get("element_index").map(|v| !v.is_null()).unwrap_or(false)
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
        self.po_dzialaniu(&okno, &format!("przewinięcie {kierunek} ×{ile}"), &delivery, json!({}))
    }

    /// Pole hasła pokazuje kropki, więc dopisku do starego hasła nie widać: wpisanie zawsze zastępuje całość.
    fn zaznacz_stare_haslo(&self, okno: &Okno, el: &Cel) -> bool {
        self.obiekt(okno, &el.0, el.1, el.2.as_deref())
            .and_then(|obiekt| self.js(&el.0, &obiekt, JS_ZAZNACZ_HASLO, &[], true))
            .is_ok_and(|w| w == Value::Bool(true))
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
            let nowy = format!("{obecny}{}", tekst.trim_end_matches(['\r', '\n']));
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
            // Pole daty i godziny nie przyjmuje wpisanego tekstu, tylko cyfry w częściach albo całą wartość.
            if let Some(cel) = el.as_ref()
                && !tekst.contains(['\r', '\n'])
                && let Some(pole) = self.pole_czasu(&okno, cel)
            {
                return self.ustaw_wartosc(&okno, cel, (x, y), Some(&pole), &tekst);
            }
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
            if !tekst.is_empty() {
                if let Some(el) = el.as_ref() {
                    self.fokus_po_kliknieciu(&okno, el, x, y)?;
                } else {
                    let trafienie = self.trafienie(&okno, x, y);
                    self.sprawdz_fokus_w(&okno, trafienie.as_ref())?;
                }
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
        let tresc = tekst.trim_end_matches(['\r', '\n']);
        let pole = if tresc.is_empty() {
            None
        } else {
            self.element_fokusu(&okno).ok().flatten()
        };
        let zastapione = pole.as_ref().is_some_and(|el| self.zaznacz_stare_haslo(&okno, el));
        let odczyt = || pole.as_ref().and_then(|el| self.odczyt_pola(&okno, el));
        // Enter na końcu może wysłać formularz i wyczyścić pole, więc treść czytamy tuż przed nim.
        let mut przed_enterem = None;
        let mut wpisane = 0;
        for czesc in &podziel_linie(&tekst) {
            let c = czesc.as_str();
            if c == "\r\n" || c == "\n" || c == "\r" {
                if wpisane == tresc.len() && przed_enterem.is_none() {
                    przed_enterem = odczyt();
                }
                self.klawisz(&okno, "Return", &[])?;
                if ma_dialog(&okno) {
                    break;
                }
            } else if !c.is_empty() {
                self.wejscie(&okno, "Input.insertText", json!({"text": czesc}), None)?;
            }
            wpisane += czesc.len();
        }
        let liczba_znakow = tekst.chars().count();
        let stare = if zastapione { " w miejsce starego hasła" } else { "" };
        let opis = format!("wpisano {liczba_znakow} znaków{stare}");
        let wynik = self.po_dzialaniu(&okno, &opis, &delivery, json!({}))?;
        let po = if tresc.len() == tekst.len() && !ma_dialog(&okno) {
            odczyt()
        } else {
            przed_enterem
        };
        let dowod = self.dowod_wpisu(po.as_ref(), tresc, true);
        Ok(self.z_dowodem(wynik, &opis, dowod))
    }

    pub(crate) fn set_value(&self, args: &Value) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        let (x, y, el) = self.punkt_celu(&okno, args, "set_value", true)?;
        let wartosc = str_or_empty(args.get("value"));
        if el.as_ref().is_some_and(|c| c.0.as_str() == "pasek") {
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
        if el.is_none() || el.as_ref().is_some_and(|c| c.0.as_str() == "dialog") {
            return Ok(blad(
                "cel",
                "set_value wymaga elementu strony (element_token)",
                json!({}),
            ));
        }
        let cel = el.unwrap();
        let pole = self.pole_czasu(&okno, &cel);
        self.ustaw_wartosc(&okno, &cel, (x, y), pole.as_ref(), &wartosc)
    }

    /// Cechy pola daty albo godziny (`JS_POLE_CZASU`); `None` dla każdego innego elementu.
    fn pole_czasu(&self, okno: &Okno, cel: &Cel) -> Option<Value> {
        if matches!(cel.0.as_str(), "pasek" | "dialog") {
            return None;
        }
        let obiekt = self.obiekt(okno, &cel.0, cel.1, cel.2.as_deref()).ok()?;
        let pole = self.js(&cel.0, &obiekt, JS_POLE_CZASU, &[], true).ok()?;
        pole.is_object().then_some(pole)
    }

    /// Dzień, miesiąc, godzina albo AM/PM pola daty: klik w tę część i klawisze, jak z klawiatury.
    fn wpisz_czesc_czasu(
        &self,
        okno: &Okno,
        cel: &Cel,
        (x, y): (f64, f64),
        pole: &Value,
        wartosc: &str,
    ) -> Wynik<Value> {
        let cala = match pole.get("typ").and_then(Value::as_str) {
            Some("time") => "GG:MM",
            Some("datetime-local") => "RRRR-MM-DDTGG:MM",
            Some("month") => "RRRR-MM",
            Some("week") => "RRRR-Wnn",
            _ => "RRRR-MM-DD",
        };
        let liczba = |k: &str| pole.get(k).and_then(Value::as_i64);
        let (min, max) = (liczba("min").unwrap_or(0), liczba("max").unwrap_or(0));
        let chciana = wartosc.parse::<i64>().ok();
        let klawisze: String = match chciana {
            Some(n) if max > 2 && (min..=max).contains(&n) => format!("{n:00$}", if max > 999 { 4 } else { 2 }),
            None if matches!(wartosc.to_lowercase().as_str(), "am" | "pm") && max <= 2 => wartosc[..1].to_lowercase(),
            _ => {
                let zakres = if max > 2 {
                    format!("liczby od {min} do {max}")
                } else {
                    "AM albo PM".to_owned()
                };
                return Ok(blad(
                    "set_value",
                    format!(
                        "set_value: ta część pola przyjmuje {zakres}, a nie „{wartosc}”; ustaw całą wartość ({cala})"
                    ),
                    json!({}),
                ));
            }
        };
        let (x, y) = self.dojedz(okno, Some(cel), x, y)?;
        self.mysz(okno, x, y, "left", 1, 0, Some(cel))?;
        self.fokus_po_kliknieciu(okno, cel, x, y)?;
        for k in klawisze.chars() {
            self.klawisz(okno, &k.to_string(), &[])?;
        }
        let po = self.po_dzialaniu(okno, "wartość ustawiona", "background", json!({}))?;
        let teraz = self.pole_czasu(okno, cel).unwrap_or(Value::Null);
        let tekst = str_wartosci(teraz.get("tekst"));
        let zgodne = match chciana {
            Some(n) => teraz.get("teraz").and_then(Value::as_i64) == Some(n),
            None => tekst.eq_ignore_ascii_case(wartosc),
        };
        let calosc = self
            .odczyt_pola(okno, cel)
            .and_then(|p| p.wartosc)
            .filter(|w| !w.is_empty())
            .map_or("całe pole jest jeszcze niepełne".to_owned(), |w| {
                format!("całe pole ma „{w}”")
            });
        let opis = if zgodne {
            format!("ta część pola ma „{tekst}”, {calosc}")
        } else {
            format!("ta część pola ma „{tekst}”, a nie „{wartosc}”; ustaw całą wartość ({cala})")
        };
        let dowod = json!({"confirmed": zgodne, "text": opis, "exact": zgodne});
        Ok(self.z_dowodem(po, "wartość ustawiona", Some(dowod)))
    }

    /// Wartość elementu `cel`; `pole`: cechy pola daty, gdy to ono (jego część przyjmuje swoją liczbę albo całą wartość pola).
    fn ustaw_wartosc(
        &self,
        okno: &Okno,
        cel: &Cel,
        punkt: (f64, f64),
        pole: Option<&Value>,
        wartosc: &str,
    ) -> Wynik<Value> {
        if let Some(p) = pole.filter(|p| p.get("czesc").is_some_and(prawda))
            && !wartosc.contains(['-', ':'])
        {
            return self.wpisz_czesc_czasu(okno, cel, punkt, p, wartosc.trim());
        }
        let argumenty = [Value::String(wartosc.to_owned())];
        let wynik_js = (|| -> Wynik<Value> {
            let obiekt = self.obiekt(okno, &cel.0, cel.1, cel.2.as_deref())?;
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
            return Ok(blad("set_value", format!("set_value: {powod}"), json!({})));
        }
        // Lista wyboru przyjmuje też wartość opcji, a pokazuje jej napis.
        let ustawiona = str_wartosci(wynik.get("wartosc"));
        let po = self.po_dzialaniu(okno, "wartość ustawiona", "background", json!({}))?;
        let pole = self.odczyt_pola(okno, cel);
        let chciane = if wynik.get("lista").is_some_and(prawda) {
            ustawiona.as_str()
        } else {
            wartosc
        };
        let dowod = self.dowod_wpisu(pole.as_ref(), chciane, false);
        Ok(self.z_dowodem(po, "wartość ustawiona", dowod))
    }
}
