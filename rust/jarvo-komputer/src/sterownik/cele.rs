use super::*;

use base64::Engine as _;

static WZOR_CHROME: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"Chrome/([\d.]+)").unwrap());

pub(crate) fn tekst_bledu_cdp(e: &BladCdp) -> String {
    match e {
        BladCdp::Blad { tekst, .. } | BladCdp::KoniecPrzegladarki { tekst, .. } | BladCdp::KoniecCelu { tekst, .. } => {
            tekst.clone()
        }
        BladCdp::Przerwane(io) | BladCdp::System(io) => io.to_string(),
        BladCdp::ZlyStatus(s) => format!("invalid wait status: {s}"),
    }
}

fn maszyna_arch() -> String {
    #[cfg(windows)]
    {
        std::env::var("PROCESSOR_ARCHITEW6432")
            .or_else(|_| std::env::var("PROCESSOR_ARCHITECTURE"))
            .unwrap_or_else(|_| std::env::consts::ARCH.to_owned())
            .to_lowercase()
    }
    #[cfg(not(windows))]
    {
        std::env::consts::ARCH.to_lowercase()
    }
}

fn bez_domeny_testowej(url: &str) -> &str {
    match DOMENA_TESTOWA.find(url) {
        Some(m) => &url[m.end()..],
        None => url,
    }
}

fn bez_zapytania(url: &str) -> &str {
    match url.find(|c| c == '?' || c == '#') {
        Some(i) => &url[..i],
        None => url,
    }
}

fn typ_mime(nazwa: &str) -> String {
    let ext = match nazwa.rsplit_once('.') {
        Some((_, e)) => e.to_lowercase(),
        None => String::new(),
    };
    let typ = match ext.as_str() {
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" | "mjs" => "text/javascript",
        "json" => "application/json",
        "txt" | "text" => "text/plain",
        "xml" => "application/xml",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/vnd.microsoft.icon",
        "pdf" => "application/pdf",
        "wasm" => "application/wasm",
        "csv" => "text/csv",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "mp3" => "audio/mpeg",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    };
    typ.to_owned()
}

impl Sterownik {
    pub(crate) fn wzorce_fetch(&self) -> Value {
        let mut wzorce = vec![json!({"urlPattern": "file://*"})];
        if self.strona_testowa.is_some() {
            for w in WZORCE_TESTOWE.iter() {
                wzorce.push(json!({"urlPattern": w}));
            }
        }
        #[cfg(feature = "proby")]
        if let Some(hak) = self.hak_proby.get() {
            wzorce.extend(hak.wzorce_fetch());
        }
        Value::Array(wzorce)
    }

    pub(crate) fn ua_bez_headless(&self) -> Value {
        let (ua, produkt) = {
            let stan = self.stan();
            (stan.ua.clone().unwrap_or_default(), stan.produkt.clone())
        };
        self.ua_bez_headless_z(&ua, &produkt)
    }

    fn ua_bez_headless_z(&self, ua_b: &str, produkt: &str) -> Value {
        let ua = ua_b.replace("HeadlessChrome", "Chrome");
        let zrodlo = if produkt.is_empty() { ua.as_str() } else { produkt };
        let pelna = WZOR_CHROME
            .captures(zrodlo)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_owned())
            .unwrap_or_else(|| "0.0.0.0".to_owned());
        let system = match std::env::consts::OS {
            "windows" => "Windows",
            "macos" => "macOS",
            _ => "Linux",
        };
        let (marki, pelne_wersje) = marki_chromium(&pelna, self.marka.as_deref());
        let maszyna = maszyna_arch();
        let arm = maszyna == "arm64" || maszyna == "aarch64";
        let platforma = match system {
            "Windows" => "Win32",
            "macOS" => "MacIntel",
            _ => "Linux x86_64",
        };
        json!({
            "userAgent": &ua,
            "acceptLanguage": "pl-PL,pl,en-US,en",
            "platform": platforma,
            "userAgentMetadata": {
                "brands": marki,
                "fullVersionList": pelne_wersje,
                "fullVersion": &pelna,
                "platform": system,
                "platformVersion": "",
                "architecture": if arm { "arm" } else { "x86" },
                "model": "",
                "mobile": false,
                "bitness": "64",
                "wow64": false,
                "formFactors": ["Desktop"]
            }
        })
    }

    pub(crate) fn przygotuj_cel(&self, sesja: &str, info: &Value, rodzic: Option<&str>) {
        let typ = info.get("type").and_then(Value::as_str);
        let mut polecenia: Vec<(&'static str, Value)> = vec![
            ("Fetch.enable", json!({"patterns": self.wzorce_fetch()})),
            ("Page.enable", json!({})),
            ("Page.setInterceptFileChooserDialog", json!({"enabled": self.w_tle})),
            ("Accessibility.enable", json!({})),
            ("Network.enable", json!({})),
            (
                "Target.setAutoAttach",
                json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true}),
            ),
        ];
        let (ua, produkt) = {
            let stan = self.stan();
            (stan.ua.clone().unwrap_or_default(), stan.produkt.clone())
        };
        let ma_headless = produkt.contains("HeadlessChrome") || ua.contains("HeadlessChrome");
        if matches!(typ, Some("page") | Some("iframe")) && (self.w_tle || ma_headless) {
            polecenia.push(("Emulation.setUserAgentOverride", self.ua_bez_headless_z(&ua, &produkt)));
        }
        polecenia.push(("Runtime.runIfWaitingForDebugger", json!({})));
        let sesja_val = Some(Value::String(sesja.to_owned()));
        let mut oczekiwania: Vec<Oczekiwanie> = Vec::new();
        for (metoda, params) in polecenia {
            match self.b.nadaj(metoda, params, sesja_val.clone(), &mut || Ok(())) {
                Ok(o) => oczekiwania.push(o),
                Err(_) => return,
            }
        }
        let koniec = czas() + CZAS_PRZYGOTOWANIA as f64;
        let mut bledy: Vec<String> = Vec::new();
        for o in oczekiwania {
            let zostalo = (koniec - czas()).max(0.0);
            match o.wynik(zostalo, &mut || Ok(())) {
                Ok(_) => {}
                Err(BladCdp::KoniecCelu { .. }) => return,
                Err(e) => bledy.push(format!("{}: {}", o.metoda(), przyciety(&tekst_bledu_cdp(&e), 120))),
            }
        }
        if !bledy.is_empty() {
            self.log(format!(
                "sterownik: przygotowanie celu {}: {}",
                tekst_py(info.get("type")),
                bledy.join("; ")
            ));
        }
        let okno = if typ == Some("page") && rodzic.is_none() {
            self.okno_sesji(Some(sesja))
        } else {
            None
        };
        let Some(okno) = okno else {
            return;
        };
        {
            let mut d = okno.stan();
            d.gotowe = true;
        }
        {
            let _stan = self.stan();
            self.nowe_okno.notify_all();
        }
        let url = {
            let d = okno.stan();
            d.url.clone()
        };
        if schemat_zakazany(&url) {
            self.zawroc(Some(sesja), &url);
        }
    }

    pub(crate) fn zdarzenie(&self, metoda: &str, p: &Value, sesja: Option<&str>) {
        if metoda == "Target.attachedToTarget" {
            self.dolaczony(p, sesja);
        } else if metoda == "Target.detachedFromTarget" {
            let s = p.get("sessionId").and_then(Value::as_str);
            self.odlaczony(s);
        } else if metoda == "Target.targetInfoChanged" {
            let info = p.get("targetInfo").filter(|v| prawda(*v));
            let url = tekst_lub_pusty(info.and_then(|i| i.get("url")));
            let tytul = tekst_lub_pusty(info.and_then(|i| i.get("title")));
            let okno = {
                let stan = self.stan();
                let nr = info
                    .and_then(|i| i.get("targetId"))
                    .map(|v| tekst_py(Some(v)))
                    .and_then(|t| stan.po_celu.get(&t).copied());
                nr.and_then(|n| stan.okna.get(&n).cloned())
            };
            if let Some(okno) = &okno {
                let mut d = okno.stan();
                d.tytul = tytul;
                d.url = url.clone();
            }
            if let Some(okno) = okno {
                if schemat_zakazany(&url) {
                    let sesja_okna = okno.sesja.clone();
                    self.uruchom_w_tle(move |st| st.zawroc(Some(&sesja_okna), &url));
                }
            }
        } else if metoda == "Page.javascriptDialogOpening" {
            if let Some(okno) = self.okno_sesji(sesja) {
                let dialog = json!({
                    "typ": tekst_lub(p.get("type"), "alert"),
                    "wiadomosc": tekst_lub_pusty(p.get("message")),
                    "domyslny": tekst_lub_pusty(p.get("defaultPrompt")),
                    "tekst": null,
                    "sesja": sesja
                });
                {
                    let mut d = okno.stan();
                    d.dialog = Some(dialog);
                }
            }
        } else if metoda == "Page.javascriptDialogClosed" {
            if let Some(okno) = self.okno_sesji(sesja) {
                let mut d = okno.stan();
                d.dialog = None;
            }
        } else if metoda == "Page.fileChooserOpened" {
            if let Some(okno) = self.okno_sesji(sesja) {
                let tryb = p.get("mode").cloned().unwrap_or(Value::Null);
                let wybor_pliku = json!({
                    "tryb": &tryb,
                    "czas": czas_epoch()
                });
                let wybor_wlasciciela = json!({
                    "tryb": &tryb,
                    "czas": czas(),
                    "sesja": sesja,
                    "wezel": p.get("backendNodeId").cloned().unwrap_or(Value::Null)
                });
                {
                    let mut d = okno.stan();
                    d.wybor_pliku = Some(wybor_pliku);
                    d.wybor_wlasciciela = Some(wybor_wlasciciela);
                }
                self.log("sterownik: strona otworzyła wybór pliku (robi go właściciel)");
            }
        } else if metoda == "Page.screencastFrame" {
            self.klatka(p, sesja);
        } else if metoda == "Page.frameStartedNavigating" || metoda == "Page.frameNavigated" {
            let mut url = tekst_lub_pusty(p.get("url"));
            if url.is_empty() {
                url = p
                    .get("frame")
                    .and_then(Value::as_object)
                    .and_then(|f| f.get("url"))
                    .map(|v| tekst_lub_pusty(Some(v)))
                    .unwrap_or_default();
            }
            if metoda == "Page.frameNavigated" {
                if let Some(okno) = self.okno_sesji(sesja) {
                    let frame = p.get("frame").and_then(Value::as_object);
                    let ramka = frame.and_then(|f| f.get("id")).and_then(Value::as_str);
                    let ma_rodzica = frame.and_then(|f| f.get("parentId")).map(prawda).unwrap_or(false);
                    {
                        let mut d = okno.stan();
                        if let (Some(s), Some(r)) = (sesja, ramka) {
                            d.swiaty
                                .retain(|(ss, rr), _| !(ss.as_str() == s && rr.as_str() == r));
                        }
                        if Some(okno.sesja.as_str()) == sesja && !ma_rodzica {
                            d.pasek = None;
                        }
                    }
                }
            } else if !tekst_lub_pusty(p.get("navigationType"))
                .to_lowercase()
                .contains("samedocument")
            {
                let ramka = p.get("frameId").and_then(Value::as_str);
                self.ladowanie(sesja, ramka, true);
            }
            if schemat_zakazany(&url) {
                let sesja_opt = sesja.map(str::to_owned);
                self.uruchom_w_tle(move |st| st.zawroc(sesja_opt.as_deref(), &url));
            }
        } else if metoda == "Page.frameStartedLoading" || metoda == "Page.frameStoppedLoading" {
            let ramka = p.get("frameId").and_then(Value::as_str);
            self.ladowanie(sesja, ramka, metoda == "Page.frameStartedLoading");
        } else if metoda == "Runtime.executionContextsCleared" {
            if let Some(okno) = self.okno_sesji(sesja) {
                if let Some(s) = sesja {
                    let mut d = okno.stan();
                    d.swiaty.retain(|(sess, _), _| sess.as_str() != s);
                }
            }
        } else if metoda == "Fetch.requestPaused" {
            let p_kopia = p.clone();
            let sesja_kopia = sesja.map(str::to_owned);
            self.uruchom_w_tle(move |st| {
                st.zadanie_fetch(&p_kopia, sesja_kopia.as_deref());
            });
        } else if metoda == "Network.requestWillBeSent" {
            if p.get("type")
                .and_then(Value::as_str)
                .is_some_and(|t| TYPY_SIECI.contains(&t))
            {
                if let Some(okno) = self.okno_sesji(sesja) {
                    let mut d = okno.stan();
                    if d.siec.len() > 500 {
                        let mut klucze: Vec<(String, f64)> = d.siec.iter().map(|(k, v)| (k.clone(), *v)).collect();
                        klucze.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
                        for (k, _) in klucze.into_iter().take(250) {
                            d.siec.remove(&k);
                        }
                    }
                    d.siec.insert(tekst_py(p.get("requestId")), czas());
                }
            }
        } else if metoda == "Network.loadingFinished" || metoda == "Network.loadingFailed" {
            let id = tekst_py(p.get("requestId"));
            if let Some(okno) = self.okno_sesji(sesja) {
                let mut d = okno.stan();
                d.siec.remove(&id);
            }
        } else if metoda == "Browser.downloadWillBegin" {
            self.pobranie_start(p);
        } else if metoda == "Browser.downloadProgress" {
            self.pobranie_postep(p);
        } else if metoda == "Inspector.targetCrashed" || metoda == "Target.targetCrashed" {
            let okno = if metoda == "Inspector.targetCrashed" {
                self.okno_sesji(sesja)
            } else {
                let stan = self.stan();
                let nr = p
                    .get("targetId")
                    .map(|v| tekst_py(Some(v)))
                    .and_then(|t| stan.po_celu.get(&t).copied());
                nr.and_then(|n| stan.okna.get(&n).cloned())
            };
            let Some(okno) = okno else {
                self.log("sterownik: karta przeglądarki padła");
                return;
            };
            self.uruchom_w_tle(move |st| st.podnies(okno));
        }
    }

    pub(crate) fn ladowanie(&self, sesja: Option<&str>, ramka: Option<&str>, start: bool) {
        if let Some(okno) = self.okno_sesji(sesja) {
            if ramka == Some(okno.target_id.as_str()) {
                let mut d = okno.stan();
                d.laduje = if start { czas() } else { 0.0 };
            }
        }
    }

    pub(crate) fn dolaczony(&self, p: &Value, rodzic: Option<&str>) {
        let info = p.get("targetInfo").filter(|v| prawda(*v));
        let typ = info.and_then(|i| i.get("type")).and_then(Value::as_str);
        let sesja = match p.get("sessionId").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            Some(s) => s.to_owned(),
            None => return,
        };
        if typ == Some("page") && rodzic.is_none() {
            let url = tekst_lub_pusty(info.and_then(|i| i.get("url")));
            if url.starts_with("devtools:") || url.starts_with("chrome-extension:") {
                return;
            }
            let target_id = tekst_py(info.and_then(|i| i.get("targetId")));
            let tytul = tekst_lub_pusty(info.and_then(|i| i.get("title")));
            let opener_id = tekst_lub_pusty(info.and_then(|i| i.get("openerId")));
            let otwierajaca = {
                let stan = self.stan();
                stan.po_celu
                    .get(&opener_id)
                    .and_then(|n| stan.okna.get(n))
                    .cloned()
            };
            let wl_otwierajacej = match otwierajaca {
                Some(otw) => {
                    let d = otw.stan();
                    d.wlasciciel.clone()
                }
                None => None,
            };
            let mut okno = Okno::nowy(0, target_id.clone(), sesja.clone());
            {
                let mut d = okno.stan();
                d.tytul = tytul;
                d.url = url;
                if let Some(wl) = wl_otwierajacej.as_deref() {
                    d.wlasciciel = Some(wl.to_owned());
                    d.byly = Some(wl.to_owned());
                }
            }
            let mut stan = self.stan();
            stan.nr += 1;
            okno.nr = stan.nr;
            let nr = okno.nr;
            stan.okna.insert(nr, okno.clone());
            stan.po_celu.insert(target_id, nr);
            stan.aktywne = Some(nr);
            if let Some(wl) = wl_otwierajacej {
                stan.aktywne_wl.insert(wl, nr);
            }
            self.nowe_okno.notify_all();
        } else if typ == Some("iframe") {
            let rodzic_str = rodzic.unwrap_or("");
            let rodzic_opt = if rodzic_str.is_empty() { None } else { Some(rodzic_str) };
            let okno = {
                let stan = self.stan();
                Self::okno_sesji_w_stanie(&stan, rodzic_opt)
            };
            if let Some(okno) = okno {
                let target_id = tekst_py(info.and_then(|i| i.get("targetId")));
                {
                    let mut d = okno.stan();
                    d.ramki.insert(target_id.clone(), sesja.clone());
                }
                let mut stan = self.stan();
                stan.sesje_ramek
                    .insert(sesja.clone(), (okno.nr, target_id, rodzic_str.to_owned()));
            }
        } else if typ != Some("page") {
            self.uruchom_w_tle(move |st| st.pusc(&sesja));
            return;
        }
        let info_kopia = info.cloned().unwrap_or_else(|| json!({}));
        let rodzic_kopia = rodzic.map(str::to_owned);
        self.uruchom_w_tle(move |st| {
            st.przygotuj_cel(&sesja, &info_kopia, rodzic_kopia.as_deref());
        });
    }

    pub(crate) fn podnies(&self, okno: Okno) {
        let teraz = czas();
        let ile;
        {
            let mut d = okno.stan();
            if let Some(&ostatni) = d.padniecia.last() {
                if teraz - ostatni < 2.0 {
                    return;
                }
            }
            d.padniecia.retain(|t| teraz - *t < 60.0);
            d.padniecia.push(teraz);
            ile = d.padniecia.len();
        }
        if ile > PODNIESIENIA as usize {
            let url = {
                let d = okno.stan();
                d.url.clone()
            };
            self.log(format!(
                "sterownik: karta {} padła {ile} razy w minutę, zostawiam ją (adres: {})",
                okno.nr,
                przyciety(&url, 120)
            ));
            return;
        }
        self.log(format!(
            "sterownik: karta {} padła, wczytuję ją ponownie ({ile}/{})",
            okno.nr, PODNIESIENIA
        ));
        std::thread::sleep(Duration::from_secs_f64(0.5));
        let mut bez = || -> std::io::Result<()> { Ok(()) };
        if let Err(e) = self.b.wyslij(
            "Page.reload",
            json!({}),
            sesja_wartosc(Some(okno.sesja.as_str())),
            Some(20.0),
            &mut bez,
        ) {
            self.log(format!(
                "sterownik: ponowne wczytanie karty {}: {}",
                okno.nr,
                przyciety(&tekst_bledu_cdp(&e), 120)
            ));
        }
    }

    pub(crate) fn pusc(&self, sesja: &str) {
        let _ = self.cdp_czas(sesja, "Runtime.runIfWaitingForDebugger", json!({}), 5.0);
    }

    pub(crate) fn odlaczony(&self, sesja: Option<&str>) {
        let Some(sesja) = sesja else {
            return;
        };
        let iframe: Option<Vec<(Okno, String)>> = {
            let mut stan = self.stan();
            if stan.sesje_ramek.contains_key(sesja) {
                let mut odchodza: Vec<String> = vec![sesja.to_owned()];
                let mut usun: Vec<(Okno, String)> = Vec::new();
                while let Some(s) = odchodza.pop() {
                    if let Some((nr, ramka, _)) = stan.sesje_ramek.remove(&s) {
                        if let Some(okno) = stan.okna.get(&nr) {
                            usun.push((okno.clone(), ramka));
                        }
                        let nowe: Vec<String> = stan
                            .sesje_ramek
                            .iter()
                            .filter(|(_, (_, _, rodzic))| rodzic.as_str() == s.as_str())
                            .map(|(d, _)| d.clone())
                            .collect();
                        odchodza.extend(nowe);
                    }
                }
                Some(usun)
            } else {
                None
            }
        };
        if let Some(usun) = iframe {
            for (okno, ramka) in usun {
                let mut d = okno.stan();
                d.ramki.shift_remove(&ramka);
            }
            return;
        }
        let usuniete: Vec<Okno> = {
            let mut stan = self.stan();
            let do_usuniecia: Vec<u64> = stan
                .okna
                .iter()
                .filter(|(_, okno)| okno.sesja.as_str() == sesja)
                .map(|(nr, _)| *nr)
                .collect();
            let mut usuniete: Vec<Okno> = Vec::new();
            for nr in do_usuniecia {
                let Some(okno) = stan.okna.remove(&nr) else {
                    continue;
                };
                stan.po_celu.remove(&okno.target_id);
                let sesje_do_usuniecia: Vec<String> = stan
                    .sesje_ramek
                    .iter()
                    .filter(|(_, (n, _, _))| *n == nr)
                    .map(|(s, _)| s.clone())
                    .collect();
                for s in sesje_do_usuniecia {
                    stan.sesje_ramek.remove(&s);
                }
                if stan.aktywne == Some(nr) {
                    stan.aktywne = stan.okna.keys().copied().max();
                }
                usuniete.push(okno);
            }
            usuniete
        };
        for okno in &usuniete {
            let wl = {
                let d = okno.stan();
                d.wlasciciel.clone()
            };
            let Some(wl) = wl else {
                continue;
            };
            let pasuje = {
                let stan = self.stan();
                stan.aktywne_wl.get(&wl) == Some(&okno.nr)
            };
            if !pasuje {
                continue;
            }
            let zostaja: Vec<u64> = self
                .okna()
                .into_iter()
                .filter(|o| {
                    let d = o.stan();
                    d.wlasciciel.as_deref() == Some(wl.as_str())
                })
                .map(|o| o.nr)
                .collect();
            let mut stan = self.stan();
            match zostaja.into_iter().max() {
                Some(nr) => {
                    stan.aktywne_wl.insert(wl, nr);
                }
                None => {
                    stan.aktywne_wl.remove(&wl);
                }
            }
        }
    }

    pub(crate) fn okno_sesji(&self, sesja: Option<&str>) -> Option<Okno> {
        let stan = self.stan();
        Self::okno_sesji_w_stanie(&stan, sesja)
    }

    fn okno_sesji_w_stanie(stan: &Stan, sesja: Option<&str>) -> Option<Okno> {
        let sesja = sesja?;
        for okno in stan.okna.values() {
            if okno.sesja.as_str() == sesja {
                return Some(okno.clone());
            }
        }
        if let Some((nr, _, _)) = stan.sesje_ramek.get(sesja) {
            return stan.okna.get(nr).cloned();
        }
        None
    }

    pub(crate) fn zawroc(&self, sesja: Option<&str>, url: &str) {
        let klucz = sesja.map(str::to_owned);
        {
            let mut stan = self.stan();
            if stan.zawracane.contains(&klucz) {
                return;
            }
            stan.zawracane.insert(klucz.clone());
            zwieksz_statystyke_w(&mut stan, "nawigacje_zablokowane");
        }
        self.log(format!(
            "sterownik: zablokowany adres {}: w karcie",
            url.split(':').next().unwrap_or("")
        ));
        let _ = self.cdp_czas(
            sesja.unwrap_or(""),
            "Page.navigate",
            json!({"url": "about:blank"}),
            10.0,
        );
        {
            let mut stan = self.stan();
            stan.zawracane.remove(&klucz);
        }
    }

    fn wyslij_fetch(&self, sesja: Option<&str>, metoda: &str, params: Value) -> Result<Value, BladCdp> {
        let mut bez = || -> std::io::Result<()> { Ok(()) };
        self.b
            .wyslij(metoda, params, sesja_wartosc(sesja), None, &mut bez)
    }

    fn wyslij_fetch_z_logiem(&self, sesja: Option<&str>, metoda: &str, params: Value, url: &str) {
        match self.wyslij_fetch(sesja, metoda, params) {
            Ok(_) => {}
            Err(BladCdp::KoniecPrzegladarki { .. }) | Err(BladCdp::KoniecCelu { .. }) => {}
            Err(e) => self.log(format!(
                "sterownik: żądanie {}: {}",
                przyciety(bez_zapytania(url), 120),
                przyciety(&tekst_bledu_cdp(&e), 120)
            )),
        }
    }

    pub(crate) fn zadanie_fetch(&self, p: &Value, sesja: Option<&str>) {
        #[cfg(feature = "proby")]
        if self.hak_proby.get().is_some_and(|hak| hak.fetch(self, p, sesja)) {
            return;
        }
        let ident = p.get("requestId").cloned().unwrap_or(Value::Null);
        let url = p
            .get("request")
            .and_then(Value::as_object)
            .and_then(|m| m.get("url"))
            .map(|v| tekst_lub_pusty(Some(v)))
            .unwrap_or_default();
        if url
            .as_bytes()
            .get(..5)
            .is_some_and(|poczatek| poczatek.eq_ignore_ascii_case(b"file:"))
        {
            {
                let mut stan = self.stan();
                zwieksz_statystyke_w(&mut stan, "nawigacje_zablokowane");
            }
            self.wyslij_fetch_z_logiem(
                sesja,
                "Fetch.failRequest",
                json!({"requestId": &ident, "errorReason": "BlockedByClient"}),
                &url,
            );
            return;
        }
        if self.strona_testowa.is_some() && DOMENA_TESTOWA.is_match(&url) {
            if let Some((kod, naglowki, tresc)) = self.plik_testowy(&url) {
                let mut naglowki_json: Vec<Value> = Vec::new();
                for (k, v) in naglowki {
                    naglowki_json.push(json!({"name": k, "value": v}));
                }
                let body = base64::engine::general_purpose::STANDARD.encode(&tresc);
                self.wyslij_fetch_z_logiem(
                    sesja,
                    "Fetch.fulfillRequest",
                    json!({
                        "requestId": &ident,
                        "responseCode": kod,
                        "body": body,
                        "responseHeaders": naglowki_json
                    }),
                    &url,
                );
            }
            return;
        }
        self.wyslij_fetch_z_logiem(
            sesja,
            "Fetch.continueRequest",
            json!({"requestId": &ident}),
            &url,
        );
    }

    pub(crate) fn plik_testowy(&self, url: &str) -> Option<(i64, Vec<(String, String)>, Vec<u8>)> {
        let bez = bez_domeny_testowej(url);
        let bez = bez_zapytania(bez);
        let mut sciezka = if bez.is_empty() {
            "index.html".to_owned()
        } else {
            bez.to_owned()
        };
        if sciezka.starts_with("pobierz/") {
            let reszta = sciezka.split_once('/').map(|(_, r)| r).unwrap_or("");
            let zamieniona: String = reszta
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let nazwa: String = zamieniona.chars().take(80).collect();
            let nazwa = if nazwa.is_empty() { "plik".to_owned() } else { nazwa };
            let naglowki = vec![
                ("Content-Type".to_owned(), "application/octet-stream".to_owned()),
                ("Cache-Control".to_owned(), "no-store".to_owned()),
                (
                    "Content-Disposition".to_owned(),
                    format!("attachment; filename=\"{nazwa}\""),
                ),
            ];
            return Some((200, naglowki, b"plik testowy Jarvo\n".to_vec()));
        }
        if sciezka.ends_with('/') {
            sciezka.push_str("index.html");
        }
        let strona = self.strona_testowa.as_ref()?;
        let baza = strona.canonicalize().unwrap_or_else(|_| strona.clone());
        let cel = match strona.join(&sciezka).canonicalize() {
            Ok(p) => p,
            Err(_) => {
                let naglowki = vec![
                    ("Content-Type".to_owned(), "text/plain; charset=utf-8".to_owned()),
                    ("Cache-Control".to_owned(), "no-store".to_owned()),
                ];
                return Some((404, naglowki, b"nie ma".to_vec()));
            }
        };
        if !cel.starts_with(&baza) || !cel.is_file() {
            let naglowki = vec![
                ("Content-Type".to_owned(), "text/plain; charset=utf-8".to_owned()),
                ("Cache-Control".to_owned(), "no-store".to_owned()),
            ];
            return Some((404, naglowki, b"nie ma".to_vec()));
        }
        let typ = typ_mime(cel.file_name().and_then(|n| n.to_str()).unwrap_or(""));
        let z_charset =
            typ.starts_with("text/") || matches!(typ.as_str(), "application/javascript" | "application/json");
        let typ = if z_charset {
            format!("{typ}; charset=utf-8")
        } else {
            typ
        };
        let naglowki = vec![
            ("Content-Type".to_owned(), typ),
            ("Cache-Control".to_owned(), "no-store".to_owned()),
        ];
        let tresc = std::fs::read(&cel).ok()?;
        Some((200, naglowki, tresc))
    }
}
