use super::*;

fn prawda(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|x| x != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn tekst_pythona(v: &Value) -> String {
    match v {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Array(_) | Value::Object(_) => v.to_string(),
    }
}

fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(v) if prawda(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn napis_z(v: Option<&Value>) -> String {
    napis(&str_or_empty(v))
}

fn rola_ax(n: &Value) -> String {
    str_or_empty(n.get("role").and_then(|r| r.get("value")))
}

impl Sterownik {
    pub(crate) fn ax_wezla(&self, sesja: &str, bid: i64) -> Wynik<(Option<Value>, Vec<Value>)> {
        let odp = self.cdp(
            sesja,
            "Accessibility.getPartialAXTree",
            json!({"backendNodeId": bid, "fetchRelatives": true}),
        )?;
        let puste: Vec<Value> = Vec::new();
        let wezly: &[Value] = odp
            .get("nodes")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&puste);
        let mut po_id: HashMap<&str, &Value> = HashMap::new();
        for n in wezly {
            let id = n
                .get("nodeId")
                .and_then(Value::as_str)
                .ok_or_else(|| Blad::nowy("cdp", "węzeł AX bez nodeId"))?;
            po_id.insert(id, n);
        }
        let mut wezel = wezly
            .iter()
            .find(|n| n.get("backendDOMNodeId").and_then(Value::as_i64) == Some(bid));
        let etykieta = match wezel {
            Some(w) => {
                let ignored = w.get("ignored").map(prawda).unwrap_or(false);
                !ignored && rola_ax(w).to_lowercase() == "labeltext"
            }
            None => false,
        };
        while !etykieta {
            let Some(w) = wezel else {
                break;
            };
            let ignored = w.get("ignored").map(prawda).unwrap_or(false);
            let r = rola_ax(w).to_lowercase();
            if !(ignored || POMIJANE.contains(&r.as_str())) {
                break;
            }
            let rodzic_id = w.get("parentId").and_then(Value::as_str);
            wezel = rodzic_id.and_then(|id| po_id.get(id).copied());
        }
        let mut przodkowie: Vec<Value> = Vec::new();
        let mut p = wezel
            .and_then(|w| w.get("parentId"))
            .and_then(Value::as_str)
            .and_then(|id| po_id.get(id).copied());
        while let Some(node) = p {
            if przodkowie.len() >= 8 {
                break;
            }
            let r = rola_ax(node);
            let r_low = r.to_lowercase();
            let ignored = node.get("ignored").map(prawda).unwrap_or(false);
            if !ignored && !POMIJANE.contains(&r_low.as_str()) {
                let nazwa = napis_z(node.get("name").and_then(|n| n.get("value")));
                przodkowie.push(json!({"rola": dom::rola_zasad(&r, ""), "nazwa": nazwa}));
            }
            p = node
                .get("parentId")
                .and_then(Value::as_str)
                .and_then(|id| po_id.get(id).copied());
        }
        Ok((wezel.cloned(), przodkowie))
    }

    pub(crate) fn opis_wezla(
        &self,
        okno: &Okno,
        sesja: &str,
        bid: i64,
        ramka: Option<&str>,
    ) -> Option<Value> {
        (|| -> Wynik<Value> {
            let (wezel, przodkowie) = self.ax_wezla(sesja, bid)?;
            let obiekt = self.obiekt(okno, sesja, bid, ramka)?;
            let dom = self.js(sesja, &obiekt, JS_OPIS, &[], true)?;
            let rola_w = wezel
                .as_ref()
                .and_then(|w| w.get("role"))
                .and_then(|r| r.get("value"));
            let rola_cdp = if rola_w.map(prawda).unwrap_or(false) {
                tekst_pythona(rola_w.unwrap())
            } else {
                let tag = dom.get("tag");
                if tag.map(prawda).unwrap_or(false) {
                    tekst_pythona(tag.unwrap())
                } else {
                    String::new()
                }
            };
            let mut nazwa = napis_z(
                wezel
                    .as_ref()
                    .and_then(|w| w.get("name"))
                    .and_then(|n| n.get("value")),
            );
            if nazwa.is_empty() && rola_cdp.to_lowercase() == "labeltext" {
                nazwa = napis_z(dom.get("tekst"));
            }
            let typ = str_or_empty(dom.get("typ"));
            let rola = dom::rola_zasad(&rola_cdp, &typ);
            let mut atrybuty = Map::new();
            for (klucz, wartosc) in [
                ("tag", dom.get("tag")),
                ("html-input-name", dom.get("nazwa")),
                ("text-input-type", dom.get("typ")),
                ("autocomplete", dom.get("autocomplete")),
                ("placeholder-text", dom.get("placeholder")),
            ] {
                if let Some(v) = wartosc {
                    if prawda(v) {
                        atrybuty.insert(klucz.to_owned(), v.clone());
                    }
                }
            }
            let przodkowie_val = Value::Array(przodkowie.clone());
            let przodkowie_pierwsze =
                Value::Array(przodkowie.iter().take(5).cloned().collect());
            let plik = dom.get("plik").map(prawda).unwrap_or(false);
            let adres_ramki = str_or_empty(dom.get("adres"));
            let mut stany: Vec<Value> = Vec::new();
            let edytowalny = dom.get("edytowalny").map(prawda).unwrap_or(false);
            if edytowalny || rola == "entry" || rola == "password text" {
                stany.push(Value::String("editable".to_owned()));
            }
            if dom.get("wieloliniowy").map(prawda).unwrap_or(false) {
                stany.push(Value::String("multi-line".to_owned()));
            } else if rola == "entry" || rola == "password text" {
                stany.push(Value::String("single-line".to_owned()));
            }
            let mut el = Map::new();
            el.insert("rola".to_owned(), Value::String(rola.clone()));
            el.insert("nazwa".to_owned(), Value::String(nazwa));
            el.insert("atrybuty".to_owned(), Value::Object(atrybuty));
            el.insert("zrodlo".to_owned(), Value::String("cdp".to_owned()));
            el.insert("przodkowie".to_owned(), przodkowie_pierwsze);
            el.insert("plik".to_owned(), Value::Bool(plik));
            el.insert("sciezka_przodkow".to_owned(), przodkowie_val);
            el.insert("adres_ramki".to_owned(), Value::String(adres_ramki));
            el.insert("stany".to_owned(), Value::Array(stany));
            if dom.get("formularz").map(prawda).unwrap_or(false) {
                let forma = self.js(sesja, &obiekt, JS_FORMULARZ, &[], false)?;
                let fid = forma.get("objectId").filter(|v| prawda(v));
                let fbid = if let Some(fid) = fid {
                    let opis = self.cdp(
                        sesja,
                        "DOM.describeNode",
                        json!({"objectId": fid}),
                    )?;
                    let b = opis
                        .get("node")
                        .and_then(|n| n.get("backendNodeId"))
                        .and_then(Value::as_i64)
                        .ok_or_else(|| Blad::nowy("cdp", "brak backendNodeId"))?;
                    Some(b)
                } else {
                    None
                };
                let mut przyciski: Vec<Value> = Vec::new();
                if let Some(fbid) = fbid.filter(|b| *b != 0) {
                    let odp = self.cdp(
                        sesja,
                        "Accessibility.queryAXTree",
                        json!({"backendNodeId": fbid, "role": "button"}),
                    )?;
                    if let Some(nodes) = odp.get("nodes").and_then(Value::as_array) {
                        for n in nodes {
                            let n_nazwa = napis_z(n.get("name").and_then(|x| x.get("value")));
                            let ignored = n.get("ignored").map(prawda).unwrap_or(false);
                            if !n_nazwa.is_empty() && !ignored {
                                przyciski.push(json!({"rola": "push button", "nazwa": n_nazwa}));
                            }
                        }
                    }
                }
                el.insert("w_formularzu".to_owned(), Value::Bool(true));
                el.insert("formularz".to_owned(), Value::Array(przyciski));
            } else {
                el.insert("w_formularzu".to_owned(), Value::Bool(false));
                el.insert("formularz".to_owned(), Value::Array(Vec::new()));
            }
            Ok(Value::Object(el))
        })()
        .ok()
    }

    pub(crate) fn opis_elementu(&self, sid: &str, indeks: i64) -> Option<Value> {
        let m = self.migawka(sid)?;
        let cel = m.mapa.get(&indeks)?;
        let okno = self.okno(m.nr)?;
        let sesja = cel.0.as_str();
        let bid = cel.1;
        let ramka = cel.2.as_deref();
        if sesja == "dialog" {
            return self.opis_dialogu(&okno, bid);
        }
        if sesja == "pasek" {
            return Some(self.opis_paska());
        }
        if bid <= 0 {
            return None;
        }
        self.opis_wezla(&okno, sesja, bid, ramka)
    }

    pub(crate) fn opis_dialogu(&self, okno: &Okno, indeks: i64) -> Option<Value> {
        let (typ, wiadomosc) = {
            let dane = okno.stan();
            let d = dane.dialog.as_ref()?;
            if !prawda(d) {
                return None;
            }
            let typ = d.get("typ").cloned().unwrap_or(Value::Null);
            let wiadomosc = d.get("wiadomosc").cloned().unwrap_or(Value::Null);
            (typ, wiadomosc)
        };
        let elementy = self.migawka_dialogu(okno);
        let len = elementy.len() as i64;
        if indeks >= len {
            return None;
        }
        let idx = if indeks < 0 { len + indeks } else { indeks };
        if idx < 0 || idx >= len {
            return None;
        }
        let el = &elementy[idx as usize];
        let rola = el.get("role").cloned().unwrap_or(Value::Null);
        let etykieta = el.get("label").cloned().unwrap_or(Value::Null);
        let przodkowie = if indeks != 0 {
            vec![json!({"rola": "dialog", "nazwa": wiadomosc.clone()})]
        } else {
            Vec::new()
        };
        let akceptuje = el.get("label").and_then(Value::as_str) == Some("OK");
        let mut opis = Map::new();
        opis.insert("rola".to_owned(), rola.clone());
        opis.insert("nazwa".to_owned(), etykieta);
        opis.insert("atrybuty".to_owned(), Value::Object(Map::new()));
        opis.insert("zrodlo".to_owned(), Value::String("dialog".to_owned()));
        opis.insert("przodkowie".to_owned(), Value::Array(przodkowie));
        opis.insert("w_formularzu".to_owned(), Value::Bool(false));
        opis.insert("formularz".to_owned(), Value::Array(Vec::new()));
        opis.insert(
            "dialog".to_owned(),
            json!({"typ": typ, "wiadomosc": wiadomosc, "akceptuje": akceptuje}),
        );
        if rola.as_str() == Some("entry") {
            opis.insert(
                "stany".to_owned(),
                json!(["editable", "single-line"]),
            );
        }
        Some(Value::Object(opis))
    }
}
