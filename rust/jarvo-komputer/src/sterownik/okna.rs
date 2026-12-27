use super::cele::tekst_bledu_cdp;
use super::*;

impl Sterownik {
    pub(crate) fn okna(&self) -> Vec<Okno> {
        let mut okna: Vec<Okno> = {
            let stan = self.stan();
            stan.okna.values().cloned().collect()
        };
        okna.sort_by_key(|o| o.nr);
        okna
    }

    pub(crate) fn okno(&self, nr: u64) -> Option<Okno> {
        let stan = self.stan();
        stan.okna.get(&nr).cloned()
    }

    pub(crate) fn aktywne_okno(&self, wl: Option<&str>) -> Option<u64> {
        let (nr, okno) = {
            let stan = self.stan();
            match wl {
                None => return stan.aktywne.filter(|nr| stan.okna.contains_key(nr)),
                Some(wl) => {
                    let nr = *stan.aktywne_wl.get(wl)?;
                    (nr, stan.okna.get(&nr).cloned()?)
                }
            }
        };
        let wl = wl?;
        let d = okno.stan();
        if d.wlasciciel.as_deref() == Some(wl) {
            Some(nr)
        } else {
            None
        }
    }

    pub(crate) fn nalezy(&self, nr: u64, wl: &str) -> bool {
        let Some(okno) = self.okno(nr) else {
            return false;
        };
        let wlasciciel = okno.stan().wlasciciel.clone();
        if wlasciciel.as_deref() != Some(wl) {
            if wlasciciel.is_some() {
                return false;
            }
            // sprzątanie wolnych kart (`zwolnij_okna`) mogłoby właśnie zamykać tę kartę
            let _guard = zamek(&self.tworzenie);
            let inne = self.okna_innych(wl);
            let przypisano = {
                let mut d = okno.stan();
                let warunek = d.wlasciciel.is_none()
                    && d.gotowe
                    && !d.dialog.as_ref().map(prawda).unwrap_or(false)
                    && (d.byly.is_none() || d.byly.as_deref() == Some(wl) || puste_adresy(&d.url))
                    && d.okno_przegl.is_some()
                    && !d.okno_przegl.map(|x| inne.contains(&x)).unwrap_or(false);
                if warunek {
                    d.wlasciciel = Some(wl.to_owned());
                    d.byly = Some(wl.to_owned());
                }
                warunek
            };
            if !przypisano {
                return false;
            }
            let mut stan = self.stan();
            stan.aktywne_wl.insert(wl.to_owned(), okno.nr);
        }
        self.na_wierzch(&okno);
        true
    }

    pub(crate) fn okno_przegladarki(&self, okno: &Okno) -> Option<i64> {
        let cached = {
            let d = okno.stan();
            d.okno_przegl
        };
        if cached.is_some() {
            return cached;
        }
        let wynik = self
            .cdp_czas(
                "",
                "Browser.getWindowForTarget",
                json!({"targetId": &okno.target_id}),
                5.0,
            )
            .ok()?;
        let wid = wynik.get("windowId").and_then(jako_i64_val)?;
        {
            let mut d = okno.stan();
            d.okno_przegl = Some(wid);
        }
        Some(wid)
    }

    pub(crate) fn okna_innych(&self, wl: &str) -> HashSet<i64> {
        let okna = self.okna();
        for o in &okna {
            let _ = self.okno_przegladarki(o);
        }
        let mut wynik = HashSet::new();
        for o in okna {
            let d = o.stan();
            let wl_o = d.wlasciciel.as_deref();
            if wl_o.is_some()
                && wl_o != Some(wl)
                && let Some(w) = d.okno_przegl
            {
                wynik.insert(w);
            }
        }
        wynik
    }

    pub(crate) fn na_wierzch(&self, okno: &Okno) {
        let ma_dialog = {
            let d = okno.stan();
            d.dialog.as_ref().map(prawda).unwrap_or(false)
        };
        if !ma_dialog {
            let wynik = (|| -> Wynik<Value> {
                let ctx = self.swiat(okno, &okno.sesja, None)?;
                self.cdp_czas(
                    &okno.sesja,
                    "Runtime.evaluate",
                    json!({
                        "expression": "document.visibilityState",
                        "contextId": ctx,
                        "returnByValue": true
                    }),
                    3.0,
                )
            })();
            match wynik {
                Ok(w) => {
                    if w.get("result").and_then(|r| r.get("value")).and_then(Value::as_str) == Some("visible") {
                        return;
                    }
                }
                Err(_) => {
                    let mut d = okno.stan();
                    d.swiaty.clear();
                }
            }
        }
        let _ = self.cdp_czas("", "Target.activateTarget", json!({"targetId": &okno.target_id}), 5.0);
    }

    pub(crate) fn przypisz(&self, okno: &Okno, wl: &str) {
        {
            let mut d = okno.stan();
            d.wlasciciel = Some(wl.to_owned());
            d.byly = Some(wl.to_owned());
        }
        let mut stan = self.stan();
        stan.aktywne_wl.insert(wl.to_owned(), okno.nr);
    }

    pub(crate) fn nowa_karta(&self, nowe_okno: bool) -> Wynik<Option<Okno>> {
        let mut params = Map::new();
        params.insert("url".to_owned(), json!("about:blank"));
        if nowe_okno {
            params.insert("newWindow".to_owned(), json!(true));
        }
        let przed: HashSet<u64> = self.okna().into_iter().map(|o| o.nr).collect();
        let wynik = self.cdp("", "Target.createTarget", Value::Object(params))?;
        let cel = wynik.get("targetId").and_then(Value::as_str).map(str::to_owned);
        let koniec = czas() + CZAS_NOWEJ_KARTY;
        let mut okno: Option<Okno> = None;
        let mut byla = false;
        while czas() < koniec {
            okno = {
                let stan = self.stan();
                cel.as_deref()
                    .and_then(|c| stan.po_celu.get(c))
                    .copied()
                    .and_then(|n| stan.okna.get(&n))
                    .cloned()
            };
            let gotowe = match &okno {
                Some(o) => {
                    let d = o.stan();
                    d.gotowe
                }
                None => false,
            };
            if (okno.is_some() && gotowe) || (okno.is_none() && byla) {
                break;
            }
            byla = byla || okno.is_some();
            let stan = self.stan();
            let (g, _) = self
                .nowe_okno
                .wait_timeout(stan, Duration::from_millis(200))
                .unwrap_or_else(|e| e.into_inner());
            drop(g);
        }
        match okno {
            Some(o) if !przed.contains(&o.nr) => Ok(Some(o)),
            _ => Ok(None),
        }
    }

    pub(crate) fn okno_dla(&self, wl: &str) -> Wynik<u64> {
        let nr = match self.aktywne_okno(Some(wl)) {
            Some(nr) => nr,
            None => {
                let _guard = zamek(&self.tworzenie);
                self.wybierz_karte(wl)?
            }
        };
        if let Some(okno) = self.okno(nr) {
            self.na_wierzch(&okno);
        }
        Ok(nr)
    }

    pub(crate) fn wybierz_karte(&self, wl: &str) -> Wynik<u64> {
        let inne = self.okna_innych(wl);
        loop {
            let okna = self.okna();
            let mut wybor: Option<Okno> = None;
            for o in &okna {
                let d = o.stan();
                if d.wlasciciel.as_deref() == Some(wl) && wybor.as_ref().map(|w| w.nr < o.nr).unwrap_or(true) {
                    wybor = Some(o.clone());
                }
            }
            if wybor.is_none() {
                let mut wolne: Vec<Okno> = Vec::new();
                for o in &okna {
                    let d = o.stan();
                    if d.wlasciciel.is_none()
                        && d.gotowe
                        && d.okno_przegl.is_some()
                        && !d.okno_przegl.map(|w| inne.contains(&w)).unwrap_or(false)
                    {
                        wolne.push(o.clone());
                    }
                }
                let mut najlepszy: Option<(f64, Okno)> = None;
                for o in &wolne {
                    let d = o.stan();
                    if d.byly.as_deref() == Some(wl) {
                        let lepszy = match &najlepszy {
                            Some((czas_naj, _)) => d.zwolniona > *czas_naj,
                            None => true,
                        };
                        if lepszy {
                            najlepszy = Some((d.zwolniona, o.clone()));
                        }
                    }
                }
                wybor = najlepszy.map(|(_, o)| o);
                if wybor.is_none() {
                    for o in &wolne {
                        let d = o.stan();
                        if puste_adresy(&d.url) && !d.dialog.as_ref().map(prawda).unwrap_or(false) {
                            wybor = Some(o.clone());
                            break;
                        }
                    }
                }
            }
            if let Some(w) = wybor {
                let przypisano = {
                    let mut d = w.stan();
                    if d.wlasciciel.as_deref() == Some(wl) {
                        d.byly = Some(wl.to_owned());
                        true
                    } else if d.wlasciciel.is_none()
                        && d.gotowe
                        && d.okno_przegl.is_some()
                        && !d.okno_przegl.map(|x| inne.contains(&x)).unwrap_or(false)
                        && (d.byly.as_deref() == Some(wl)
                            || (puste_adresy(&d.url) && !d.dialog.as_ref().map(prawda).unwrap_or(false)))
                    {
                        d.wlasciciel = Some(wl.to_owned());
                        d.byly = Some(wl.to_owned());
                        true
                    } else {
                        false
                    }
                };
                if przypisano {
                    let mut stan = self.stan();
                    stan.aktywne_wl.insert(wl.to_owned(), w.nr);
                    return Ok(w.nr);
                }
                continue;
            }
            break;
        }
        let okno = self.nowa_karta(true)?;
        let Some(okno) = okno else {
            return Err(Blad::nowy(
                "okno",
                "przeglądarka nie otworzyła okna dla tego zadania; spróbuj znowu",
            ));
        };
        self.przypisz(&okno, wl);
        Ok(okno.nr)
    }

    /// Koniec zadania `wl`: jego karty są wolne, a najstarsze wolne ponad `MAKS_WOLNYCH` zamknięte. `wolno` mówi, czy
    /// tego zadania dalej nikt nie prowadzi (nowa sesja mogła je w tej chwili wznowić). Przejęcie wolnej karty
    /// (`nalezy`, `okno_dla`) czeka na ten sam zamek, więc nikt nie dostanie karty, która się zamyka.
    pub(crate) fn zwolnij_okna(&self, wl: &str, wolno: &dyn Fn() -> bool) {
        let _guard = zamek(&self.tworzenie);
        if !wolno() {
            return;
        }
        let teraz = czas();
        let okna = self.okna();
        for o in &okna {
            let mut d = o.stan();
            if d.wlasciciel.as_deref() == Some(wl) {
                d.wlasciciel = None;
                d.zwolniona = teraz;
            }
        }
        {
            let mut stan = self.stan();
            stan.aktywne_wl.remove(wl);
        }
        let mut po_zadaniach: Vec<(f64, u64, Okno)> = Vec::new();
        for o in &okna {
            let d = o.stan();
            if d.wlasciciel.is_none() && d.byly.is_some() && d.gotowe {
                po_zadaniach.push((d.zwolniona, o.nr, o.clone()));
            }
        }
        po_zadaniach.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.1.cmp(&b.1))
        });
        let bierz = po_zadaniach.len().saturating_sub(MAKS_WOLNYCH);
        for (_, _, o) in po_zadaniach.into_iter().take(bierz) {
            let otwarte = self.okna().iter().filter(|x| x.stan().gotowe).count();
            if otwarte <= 1 {
                break;
            }
            let nasza = o.stan().byly.as_deref() == Some(wl);
            if nasza && !wolno() {
                continue;
            }
            // znika ze stanu dopiero ze zdarzeniem przeglądarki, a do tego czasu nikt nie może jej wziąć
            o.stan().gotowe = false;
            if self
                .cdp_czas("", "Target.closeTarget", json!({"targetId": &o.target_id}), 5.0)
                .is_err()
            {
                o.stan().gotowe = true;
            }
        }
    }

    fn okno_z_wew(&self, args: &Value, wymagaj: bool) -> Wynik<Option<Okno>> {
        if let Some(pid_val) = args.get("pid").filter(|v| !v.is_null()) {
            let pid = self.pid();
            if !pid_rowny(pid_val, pid) {
                let pid_arg = tekst_py(Some(pid_val));
                let pid_self = pid.map(|p| p.to_string()).unwrap_or_else(|| "None".to_owned());
                return Err(Blad::nowy(
                    "pid",
                    format!("proces {pid_arg} to nie przeglądarka Jarva (pid {pid_self})"),
                ));
            }
        }
        let okno = match args.get("window_id").filter(|v| !v.is_null()) {
            Some(v) => jako_nr(v).and_then(|nr| self.okno(nr)),
            None => self.aktywne_okno(None).and_then(|nr| self.okno(nr)),
        };
        if okno.is_none() && wymagaj {
            return Err(Blad::nowy(
                "okno",
                "nie ma takiego okna przeglądarki; zrób list_windows",
            ));
        }
        Ok(okno)
    }

    pub(crate) fn okno_z(&self, args: &Value) -> Wynik<Okno> {
        match self.okno_z_wew(args, true)? {
            Some(o) => Ok(o),
            None => Err(Blad::nowy(
                "okno",
                "nie ma takiego okna przeglądarki; zrób list_windows",
            )),
        }
    }

    pub(crate) fn okno_z_opcjonalnie(&self, args: &Value) -> Wynik<Option<Okno>> {
        self.okno_z_wew(args, false)
    }

    pub(crate) fn aktywuj(&self, okno: &Okno, hq: bool) {
        if self
            .cdp_czas("", "Target.activateTarget", json!({"targetId": &okno.target_id}), 5.0)
            .is_ok()
        {
            let _ = self.cdp_czas(&okno.sesja, "Page.bringToFront", json!({}), 5.0);
        }
        if hq {
            let mut stan = self.stan();
            stan.aktywne = Some(okno.nr);
        }
    }

    pub(crate) fn launch_app(&self, args: &Value, wl: Option<&str>) -> Wynik<Value> {
        let mut urls: Vec<String> = Vec::new();
        if let Some(v) = args.get("urls")
            && prawda(v)
        {
            if let Some(arr) = v.as_array() {
                for u in arr.iter().take(8) {
                    urls.push(tekst_py(Some(u)));
                }
            } else if let Some(s) = v.as_str() {
                for ch in s.chars().take(8) {
                    urls.push(ch.to_string());
                }
            } else if let Some(obj) = v.as_object() {
                for k in obj.keys().take(8) {
                    urls.push(k.clone());
                }
            }
        }
        let mut okna: Vec<Value> = Vec::new();
        for url in urls {
            let okno = match self.nowa_karta(wl.is_some())? {
                Some(o) => o,
                None => continue,
            };
            if let Some(wl) = wl {
                self.przypisz(&okno, wl);
            }
            match self.b.wyslij(
                "Page.navigate",
                json!({"url": &url}),
                sesja_wartosc(Some(okno.sesja.as_str())),
                Some(CZAS_NAWIGACJI),
                &mut || Ok(()),
            ) {
                Ok(_) => {}
                Err(e) => self.log(format!(
                    "sterownik: nowa karta {}: {}",
                    okno.nr,
                    przyciety(&tekst_bledu_cdp(&e), 120)
                )),
            }
            {
                let mut stan = self.stan();
                stan.aktywne = Some(okno.nr);
            }
            okna.push(json!({
                "window_id": okno.nr,
                "title": "",
                "url": &url
            }));
        }
        if okna.is_empty() {
            for o in self.okna() {
                let (wlasciciel, tytul, url) = {
                    let d = o.stan();
                    (d.wlasciciel.clone(), d.tytul.clone(), d.url.clone())
                };
                if wl.is_none() || wlasciciel.as_deref() == wl {
                    okna.push(json!({
                        "window_id": o.nr,
                        "title": tytul,
                        "url": url
                    }));
                }
            }
        }
        Ok(wynik(
            format!("{APLIKACJA}: {} okien", okna.len()),
            json!({
                "pid": self.pid(),
                "name": APLIKACJA,
                "bundle_id": "chromium",
                "windows": okna
            }),
        ))
    }

    pub(crate) fn kill_app(&self, args: &Value, wl: Option<&str>) -> Wynik<Value> {
        let pid_arg = args.get("pid");
        let rowny = match (pid_arg, self.pid()) {
            (None, None) => true,
            (Some(v), None) if v.is_null() => true,
            (Some(v), Some(p)) => pid_rowny(v, Some(p)),
            _ => false,
        };
        if !rowny {
            return Ok(blad("aplikacja", "kill_app tylko dla przeglądarki Jarva", json!({})));
        }
        let stare: Vec<Okno>;
        if let Some(wl_s) = wl {
            stare = self
                .okna()
                .into_iter()
                .filter(|o| {
                    let d = o.stan();
                    d.wlasciciel.as_deref() == Some(wl_s)
                })
                .collect();
            let nowa = self.nowa_karta(true)?;
            if let Some(nowa) = nowa {
                self.przypisz(&nowa, wl_s);
            }
        } else {
            stare = self.okna();
            self.cdp("", "Target.createTarget", json!({"url": "about:blank"}))?;
        }
        for o in stare {
            let _ = self.cdp_czas("", "Target.closeTarget", json!({"targetId": &o.target_id}), 5.0);
        }
        let tekst = format!(
            "przeglądarka wyczyszczona: zamknięte karty{}, nowa pusta karta",
            if wl.is_some() { " tego zadania" } else { "" }
        );
        Ok(wynik(tekst, json!({"effect": "confirmed", "path": "cdp"})))
    }

    pub(crate) fn bring_to_front(&self, args: &Value) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        self.cdp("", "Target.activateTarget", json!({"targetId": &okno.target_id}))?;
        let _ = self.cdp_czas(&okno.sesja, "Page.bringToFront", json!({}), 5.0);
        {
            let mut stan = self.stan();
            stan.aktywne = Some(okno.nr);
        }
        Ok(wynik(
            format!("okno {} na wierzchu", okno.nr),
            json!({"effect": "confirmed", "path": "cdp"}),
        ))
    }

    pub(crate) fn odswiez_tytul(&self, okno: &Okno) {
        let ma_dialog = {
            let d = okno.stan();
            d.dialog.as_ref().map(prawda).unwrap_or(false)
        };
        if ma_dialog {
            return;
        }
        let wynik = (|| -> Wynik<Value> {
            let ctx = self.swiat(okno, &okno.sesja, None)?;
            self.cdp_czas(
                &okno.sesja,
                "Runtime.evaluate",
                json!({
                    "expression": "[document.title, location.href]",
                    "contextId": ctx,
                    "returnByValue": true
                }),
                3.0,
            )
        })();
        match wynik {
            Ok(w) => {
                let wart = w.get("result").and_then(|r| r.get("value"));
                let (tytul_w, url_w): (Option<String>, Option<String>) = match wart {
                    None => (None, None),
                    Some(v) if !prawda(v) => (None, None),
                    Some(Value::Array(a)) if a.len() == 2 => {
                        let tytul = if prawda(&a[0]) {
                            Some(tekst_py(Some(&a[0])))
                        } else {
                            None
                        };
                        let url = if prawda(&a[1]) {
                            Some(tekst_py(Some(&a[1])))
                        } else {
                            None
                        };
                        (tytul, url)
                    }
                    Some(Value::String(s)) => {
                        let mut znaki = s.chars();
                        let Some(pierwszy) = znaki.next() else {
                            let mut d = okno.stan();
                            d.swiaty.clear();
                            return;
                        };
                        let Some(drugi) = znaki.next() else {
                            let mut d = okno.stan();
                            d.swiaty.clear();
                            return;
                        };
                        if znaki.next().is_some() {
                            let mut d = okno.stan();
                            d.swiaty.clear();
                            return;
                        }
                        (Some(pierwszy.to_string()), Some(drugi.to_string()))
                    }
                    Some(Value::Object(o)) if o.len() == 2 => {
                        let mut it = o.keys();
                        let k1 = it.next().map(|s| s.to_string());
                        let k2 = it.next().map(|s| s.to_string());
                        (k1.filter(|s| !s.is_empty()), k2.filter(|s| !s.is_empty()))
                    }
                    _ => {
                        let mut d = okno.stan();
                        d.swiaty.clear();
                        return;
                    }
                };
                let mut d = okno.stan();
                if let Some(t) = tytul_w {
                    d.tytul = t;
                }
                if let Some(u) = url_w {
                    d.url = u;
                }
            }
            Err(_) => {
                let mut d = okno.stan();
                d.swiaty.clear();
            }
        }
    }

    pub(crate) fn list_windows(&self, _args: &Value, wl: Option<&str>) -> Wynik<Value> {
        if let Some(wl) = wl {
            let _ = self.okno_dla(wl)?;
        }
        let aktywne = self.aktywne_okno(wl);
        let mut okna: Vec<Value> = Vec::new();
        for o in self.okna() {
            if let Some(wl) = wl {
                let pasuje = {
                    let d = o.stan();
                    d.wlasciciel.as_deref() == Some(wl)
                };
                if !pasuje {
                    continue;
                }
            }
            self.odswiez_tytul(&o);
            let (tytul, url, rozmiar) = {
                let d = o.stan();
                (d.tytul.clone(), d.url.clone(), d.rozmiar)
            };
            let tytul = self.bez_hasla(&tytul);
            let url = self.bez_hasla(&url);
            let z_index: i64 = if Some(o.nr) == aktywne { 1000 } else { o.nr as i64 };
            okna.push(json!({
                "window_id": o.nr,
                "pid": self.pid(),
                "app_name": APLIKACJA,
                "title": tytul,
                "url": url,
                "bounds": {
                    "x": 0,
                    "y": 0,
                    "w": round_py(rozmiar.0),
                    "h": round_py(rozmiar.1)
                },
                "is_on_screen": true,
                "z_index": z_index,
                "layer": 0,
                "active": Some(o.nr) == aktywne
            }));
        }
        okna.sort_by_key(|w| -w.get("z_index").and_then(Value::as_i64).unwrap_or(0));
        Ok(wynik(format!("{} okien", okna.len()), json!({"windows": okna})))
    }

    pub(crate) fn list_apps(&self, _args: &Value, wl: Option<&str>) -> Wynik<Value> {
        let ile = if wl.is_none() {
            self.okna().len()
        } else {
            self.okna()
                .into_iter()
                .filter(|o| {
                    let d = o.stan();
                    d.wlasciciel.as_deref() == wl
                })
                .count()
        };
        Ok(wynik(
            APLIKACJA,
            json!({
                "apps": [{
                    "name": APLIKACJA,
                    "pid": self.pid(),
                    "bundle_id": "chromium",
                    "running": true,
                    "windows": ile
                }]
            }),
        ))
    }

    pub(crate) fn get_desktop_state(&self, args: &Value, konfig: &Value) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        let maks = konfig.get("max_image_dimension").and_then(jako_i64_val);
        let (dane, szer, wys, powod_zrzutu) = self.zrzut(&okno, maks)?;
        if dane.is_none() {
            let powod = powod_zrzutu
                .map(|s| s.to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| POWOD_ZRZUTU_HASLA.to_owned());
            return Ok(json!({
                "content": [{"type": "text", "text": &powod}],
                "structuredContent": {
                    "ok": true,
                    "window_id": okno.nr,
                    "screenshot_error": &powod
                },
                "isError": false
            }));
        }
        let dane = dane.unwrap();
        Ok(json!({
            "content": [
                {"type": "text", "text": format!("zrzut okna {}", okno.nr)},
                {"type": "image", "data": dane, "mimeType": "image/png"}
            ],
            "structuredContent": {
                "ok": true,
                "screenshot_width": szer,
                "screenshot_height": wys,
                "window_id": okno.nr
            },
            "isError": false
        }))
    }
}
