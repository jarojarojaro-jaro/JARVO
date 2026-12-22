use super::*;

const BRAK_WEZLA: i64 = -1;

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

impl Sterownik {
    pub(crate) fn fokus(&self, nr: u64) -> Value {
        let Some(okno) = self.okno(nr) else {
            return Value::Bool(false);
        };
        let dialog_typ = {
            let dane = okno.stan();
            match dane.dialog.as_ref() {
                Some(d) if prawda(d) => {
                    Some(d.get("typ").and_then(Value::as_str).map(|s| s.to_owned()))
                }
                _ => None,
            }
        };
        if let Some(typ) = dialog_typ {
            if typ.as_deref() == Some("prompt") {
                let n = self.migawka_dialogu(&okno).len() as i64 - 1;
                return self.opis_dialogu(&okno, n).unwrap_or(Value::Null);
            }
            return self.opis_dialogu(&okno, 1).unwrap_or(Value::Null);
        }
        let el = self.fokus_teraz(&okno);
        match &el {
            Err(_) => {
                {
                    let mut dane = okno.stan();
                    dane.fokus_oceniony = None;
                }
                Value::Bool(false)
            }
            Ok(None) => {
                {
                    let mut dane = okno.stan();
                    dane.fokus_oceniony = Some((None, czas()));
                }
                Value::Null
            }
            Ok(Some(cel)) => {
                {
                    let mut dane = okno.stan();
                    dane.fokus_oceniony = Some((Some(cel.clone()), czas()));
                }
                if cel.0.as_str() == "pasek" {
                    self.opis_paska()
                } else {
                    self.opis_wezla(&okno, &cel.0, cel.1, cel.2.as_deref())
                        .unwrap_or(Value::Bool(false))
                }
            }
        }
    }

    pub(crate) fn fokus_teraz(&self, okno: &Okno) -> Wynik<Option<Cel>> {
        let pasek = {
            let dane = okno.stan();
            dane.pasek.is_some()
        };
        if pasek {
            return Ok(Some(("pasek".to_owned(), BRAK_WEZLA, None)));
        }
        self.element_fokusu(okno)
    }

    pub(crate) fn sprawdz_fokus(&self, okno: &Okno) -> Wynik<()> {
        let ocena = {
            let mut dane = okno.stan();
            dane.fokus_oceniony.take()
        };
        let Some((ocena_el, ocena_czas)) = ocena else {
            return Ok(());
        };
        if czas() - ocena_czas > CZAS_FOKUSU {
            return Ok(());
        }
        let teraz = self.fokus_teraz(okno);
        let zgodne = match &teraz {
            Ok(v) => v == &ocena_el,
            Err(_) => false,
        };
        if !zgodne {
            return Err(Blad::nowy(
                "fokus_zmieniony",
                "fokus przeszedł na inne pole niż to, które sprawdziły twarde zasady; zrób get_window_state, kliknij pole i spróbuj jeszcze raz",
            ));
        }
        Ok(())
    }

    pub(crate) fn sprawdz_fokus_w(&self, okno: &Okno, cel: Option<&Cel>) -> Wynik<()> {
        let Some(cel) = cel else {
            return Ok(());
        };
        let dialog = {
            let dane = okno.stan();
            dane.dialog.as_ref().map(prawda).unwrap_or(false)
        };
        if dialog {
            return Ok(());
        }
        let teraz = self.element_fokusu(okno);
        if let Ok(Some(t)) = &teraz {
            if self.zawiera(okno, cel, t, false) || self.zawiera(okno, t, cel, false) {
                return Ok(());
            }
        }
        let gdzie = match &teraz {
            Err(_) => "nie udało się odczytać, które pole ma fokus".to_owned(),
            Ok(None) => "żadne pole nie ma fokusu".to_owned(),
            Ok(Some(t)) => {
                let opis = self
                    .opis_wezla(okno, &t.0, t.1, t.2.as_deref())
                    .unwrap_or(Value::Null);
                let rola = opis
                    .get("rola")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("element");
                let napis_wart = opis.get("napis").and_then(Value::as_str).unwrap_or("");
                let bez = self.bez_hasla(napis_wart);
                let skrot: String = bez.chars().take(60).collect();
                format!("fokus ma {rola} „{skrot}”")
            }
        };
        Err(Blad::nowy(
            "fokus_zmieniony",
            format!(
                "po kliknięciu fokus nie trafił do wskazanego pola ({gdzie}); zrób get_window_state i spróbuj jeszcze raz"
            ),
        ))
    }

    pub(crate) fn fokus_po_kliknieciu(
        &self,
        okno: &Okno,
        cel: &Cel,
        x: f64,
        y: f64,
    ) -> Wynik<()> {
        if let Err(e) = self.sprawdz_fokus_w(okno, Some(cel)) {
            let (sx, sy) = self.srodek(okno, cel.0.as_str(), cel.1, cel.2.as_deref())?;
            if (sx - x).abs() < 2.0 && (sy - y).abs() < 2.0 {
                return Err(e);
            }
            let (nx, ny) = self.dojedz(okno, Some(cel), sx, sy)?;
            self.mysz(okno, nx, ny, "left", 1, 0, Some(cel))?;
            return self.sprawdz_fokus_w(okno, Some(cel));
        }
        Ok(())
    }

    pub(crate) fn element_fokusu(&self, okno: &Okno) -> Wynik<Option<Cel>> {
        let mut sesja = okno.sesja.clone();
        let mut ramka: Option<String> = None;
        for _ in 0..8 {
            let ctx = self.swiat(okno, &sesja, ramka.as_deref())?;
            let w = match self.cdp(
                &sesja,
                "Runtime.callFunctionOn",
                json!({
                    "functionDeclaration": JS_FOKUS,
                    "executionContextId": ctx,
                    "returnByValue": false
                }),
            ) {
                Ok(v) => v,
                Err(_) => {
                    {
                        let mut dane = okno.stan();
                        dane.swiaty.retain(|_, v| *v != ctx);
                    }
                    let ctx = self.swiat(okno, &sesja, ramka.as_deref())?;
                    self.cdp(
                        &sesja,
                        "Runtime.callFunctionOn",
                        json!({
                            "functionDeclaration": JS_FOKUS,
                            "executionContextId": ctx,
                            "returnByValue": false
                        }),
                    )?
                }
            };
            let obiekt = w
                .get("result")
                .and_then(|r| r.get("objectId"))
                .filter(|v| prawda(v));
            let Some(obiekt) = obiekt else {
                return Ok(None);
            };
            let opis = self.cdp(
                &sesja,
                "DOM.describeNode",
                json!({"objectId": obiekt}),
            )?;
            let node = opis
                .get("node")
                .ok_or_else(|| Blad::nowy("fokus", "brak węzła"))?;
            let jest_ramka = matches!(
                node.get("nodeName").and_then(Value::as_str),
                Some("IFRAME") | Some("FRAME")
            );
            if jest_ramka {
                let fid = node
                    .get("frameId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                let Some(fid) = fid else {
                    return Err(Blad::nowy("fokus", "ramka bez dokumentu"));
                };
                let nowa_sesja = {
                    let dane = okno.stan();
                    dane.ramki
                        .iter()
                        .find(|(k, _)| k.as_str() == fid)
                        .map(|(_, v)| v.to_string())
                };
                if let Some(s) = nowa_sesja {
                    sesja = s;
                }
                ramka = Some(fid.to_owned());
                continue;
            }
            let backend = node
                .get("backendNodeId")
                .and_then(Value::as_i64)
                .ok_or_else(|| Blad::nowy("fokus", "brak backendNodeId"))?;
            return Ok(Some((sesja, backend, ramka)));
        }
        Err(Blad::nowy("fokus", "brak elementu z fokusem"))
    }
}
