use super::*;

fn na_f64(v: &Value) -> Option<f64> {
    jarvo_rdzen::fundament::json::float_json(v).ok()
}

fn float_lub_zero(v: Option<&Value>) -> f64 {
    match v {
        Some(x) if prawda(x) => na_f64(x).unwrap_or(0.0),
        _ => 0.0,
    }
}

impl Sterownik {
    /// Obszar strony karty w pikselach CSS (`Page.getLayoutMetrics`); zapamiętany do następnego zrzutu.
    pub(crate) fn zmierz(&self, okno: &Okno) -> (f64, f64) {
        if let Ok(met) = self.cdp_czas(&okno.sesja, "Page.getLayoutMetrics", json!({}), 5.0) {
            let puste = Map::new();
            let v = met
                .get("cssVisualViewport")
                .filter(|x| prawda(*x))
                .or_else(|| met.get("cssLayoutViewport").filter(|x| prawda(*x)))
                .and_then(Value::as_object)
                .unwrap_or(&puste);
            let szer = v
                .get("clientWidth")
                .filter(|x| prawda(*x))
                .and_then(na_f64);
            let wys = v
                .get("clientHeight")
                .filter(|x| prawda(*x))
                .and_then(na_f64);
            if let (Some(szer), Some(wys)) = (szer, wys) {
                let mut dane = okno.stan();
                dane.rozmiar = (szer, wys);
                dane.zmierzone = true;
                return dane.rozmiar;
            }
        }
        let dane = okno.stan();
        dane.rozmiar
    }

    /// Przewinięcie dokumentu sesji (strony albo ramki z innego procesu, każda ma swoje) w pikselach CSS.
    pub(crate) fn przewiniecie(&self, sesja: &str) -> Wynik<(f64, f64)> {
        let met = self.cdp_czas(sesja, "Page.getLayoutMetrics", json!({}), 5.0)?;
        let puste = Map::new();
        let v = met
            .get("cssLayoutViewport")
            .filter(|x| prawda(*x))
            .and_then(Value::as_object)
            .unwrap_or(&puste);
        let px = float_lub_zero(v.get("pageX"));
        let py = float_lub_zero(v.get("pageY"));
        Ok((px, py))
    }

    /// `(sesja, backendNodeId, frameId)` elementu, który dostanie kliknięcie w punkcie okna (piksele CSS), także
    /// w ramce z innego procesu; `None` poza obszarem strony albo bez odpowiedzi. `DOM.getNodeForLocation` liczy
    /// x, y w układzie dokumentu (Chromium odejmuje przewinięcie), więc do punktu okna dodajemy przewinięcie
    /// dokumentu tej sesji; warstwy z `pointer-events: none` pomija jak prawdziwe kliknięcie (obudowy banerów
    /// i powiadomień na cały ekran). Ten sam element opisują twarde zasady przy kliku w punkt.
    pub(crate) fn trafienie(&self, okno: &Okno, x: f64, y: f64) -> Option<Cel> {
        let (zmierzone, rozmiar) = {
            let dane = okno.stan();
            (dane.zmierzone, dane.rozmiar)
        };
        let (sz, wy) = if zmierzone { rozmiar } else { self.zmierz(okno) };
        if !(0.0 <= x && x < sz && 0.0 <= y && y < wy) {
            return None;
        }
        let mut sesja = okno.sesja.clone();
        let mut lx = x;
        let mut ly = y;
        for _ in 0..4 {
            let (px, py) = match self.przewiniecie(&sesja) {
                Ok(v) => v,
                Err(_) => return None,
            };
            let t = match self.cdp_czas(
                &sesja,
                "DOM.getNodeForLocation",
                json!({
                    "x": round_py(lx + px),
                    "y": round_py(ly + py),
                    "includeUserAgentShadowDOM": false,
                    "ignorePointerEventsNone": false
                }),
                5.0,
            ) {
                Ok(v) => v,
                Err(_) => return None,
            };
            let bid = match t
                .get("backendNodeId")
                .and_then(jako_i64_val)
                .filter(|b| *b != 0)
            {
                Some(b) => b,
                None => return None,
            };
            let odp = match self.cdp_czas(
                &sesja,
                "DOM.describeNode",
                json!({"backendNodeId": bid}),
                5.0,
            ) {
                Ok(v) => v,
                Err(_) => return None,
            };
            let Some(opis) = odp.get("node") else {
                return None;
            };
            let jest_ramka = matches!(
                opis.get("nodeName").and_then(Value::as_str),
                Some("IFRAME") | Some("FRAME")
            );
            let fid = if jest_ramka {
                opis.get("frameId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
            } else {
                None
            };
            if let Some(fid) = fid {
                let sesja_ramki = {
                    let dane = okno.stan();
                    dane.ramki.get(fid).cloned()
                };
                if let Some(sesja_ramki) = sesja_ramki {
                    let pud = match self.cdp_czas(
                        &sesja,
                        "DOM.getBoxModel",
                        json!({"backendNodeId": bid}),
                        5.0,
                    ) {
                        Ok(v) => v,
                        Err(_) => return None,
                    };
                    let Some(content) = pud
                        .get("model")
                        .and_then(|m| m.get("content"))
                        .and_then(Value::as_array)
                    else {
                        return None;
                    };
                    let (Some(px), Some(py)) = (
                        content.first().and_then(Value::as_f64),
                        content.get(1).and_then(Value::as_f64),
                    ) else {
                        return None;
                    };
                    sesja = sesja_ramki;
                    lx -= px;
                    ly -= py;
                    continue;
                }
            }
            if jest_ramka {
                return None; // nie znamy rzeczywistego celu po drugiej stronie ramki
            }
            return Some((
                sesja,
                bid,
                t.get("frameId").and_then(Value::as_str).map(str::to_owned),
            ));
        }
        None
    }

    /// Czy trafiony węzeł to cel albo jego potomek (także w shadow DOM); z `etykiety` także etykieta celu, gdy cel
    /// to pole wyboru (`JS_ZAWIERA_Z_ETYKIETA`).
    pub(crate) fn zawiera(&self, okno: &Okno, cel: &Cel, trafienie: &Cel, etykiety: bool) -> bool {
        let sesja = cel.0.as_str();
        let bid = cel.1;
        let ramka = cel.2.as_deref();
        let ts = trafienie.0.as_str();
        let tbid = trafienie.1;
        let tramka = trafienie.2.as_deref();
        if ts != sesja {
            return false;
        }
        if tbid == bid {
            return true;
        }
        let tramka_niepusta = tramka.filter(|t| !t.is_empty());
        let ramka_niepusta = ramka.filter(|r| !r.is_empty());
        if tramka_niepusta.is_some()
            && ramka_niepusta.is_some()
            && tramka_niepusta != ramka_niepusta
        {
            return false; // inny dokument: nie potomek
        }
        let a = match self.obiekt(okno, sesja, bid, ramka) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let ramka_traf = match tramka {
            Some(t) if !t.is_empty() => Some(t),
            _ => ramka,
        };
        let b = match self.obiekt(okno, sesja, tbid, ramka_traf) {
            Ok(v) => v,
            Err(_) => return false,
        };
        let funkcja = if etykiety {
            JS_ZAWIERA_Z_ETYKIETA
        } else {
            JS_ZAWIERA
        };
        match self.js(sesja, &a, funkcja, &[json!({"objectId": b})], true) {
            Ok(v) => prawda(&v),
            Err(_) => false,
        }
    }
}
