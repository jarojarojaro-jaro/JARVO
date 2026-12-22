use super::*;

use super::mysz::{ma_dialog, sen};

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

fn tekst_cdp(e: &BladCdp) -> String {
    match e {
        BladCdp::Blad { tekst, .. }
        | BladCdp::KoniecPrzegladarki { tekst, .. }
        | BladCdp::KoniecCelu { tekst, .. } => tekst.clone(),
        BladCdp::Przerwane(io) | BladCdp::System(io) => io.to_string(),
        BladCdp::ZlyStatus(s) => format!("invalid wait status: {s}"),
    }
}

fn tekst_bledu(b: &Blad) -> String {
    if b.kod == "cdp" {
        if let Some(t) = b.tekst.strip_prefix("przeglądarka: ") {
            return t.to_owned();
        }
    }
    b.tekst.clone()
}

/// Części `urlsplit(url)`: schemat małymi literami i `netloc` (pusty, gdy brak `//`).
pub(crate) fn podziel_url(url: &str) -> (String, String) {
    let wlasny;
    let mut url = url;
    if url.chars().any(|c| c <= '\u{20}') {
        wlasny = url
            .chars()
            .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
            .collect::<String>()
            .trim_matches(|c: char| c <= '\u{20}')
            .to_owned();
        url = &wlasny;
    }
    let mut koniec_schematu = None;
    for (i, c) in url.char_indices() {
        match c {
            ':' => {
                koniec_schematu = Some(i);
                break;
            }
            '/' | '?' | '#' => break,
            _ => {}
        }
    }
    let mut scheme = String::new();
    let mut reszta = url;
    if let Some(i) = koniec_schematu {
        if i > 0 {
            let kandydat = &url[..i];
            let mut znaki = kandydat.chars();
            if let Some(pierwszy) = znaki.next() {
                if pierwszy.is_ascii_alphabetic()
                    && znaki.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
                {
                    scheme = kandydat.to_ascii_lowercase();
                    reszta = &url[i + 1..];
                }
            }
        }
    }
    let mut netloc = String::new();
    if let Some(po) = reszta.strip_prefix("//") {
        let koniec = po.find(['/', '?', '#']).unwrap_or(po.len());
        netloc = po[..koniec].to_owned();
    }
    (scheme, netloc)
}

impl Sterownik {
    pub(crate) fn klatka(&self, p: &Value, sesja: Option<&str>) {
        let okno = self.okno_sesji(sesja);
        let meta = p.get("metadata").filter(|v| prawda(v));
        let (teraz, kiedy, ruch) = {
            let mut podglad = zamek(&self.podglad);
            if podglad.get("tryb").and_then(Value::as_str) == Some("zrzuty") {
                return;
            }
            let teraz = czas();
            let mut ruch = false;
            if let Some(o) = okno.as_ref() {
                if sesja == Some(o.sesja.as_str())
                    && p.get("data").map(prawda).unwrap_or(false)
                    && podglad.get("okno").and_then(jako_nr) == Some(o.nr)
                {
                    let nr = podglad.get("nr").and_then(jako_i64_val).unwrap_or(0) + 1;
                    let dane = p.get("data").cloned().unwrap_or(Value::Null);
                    let mut klatka = Map::new();
                    klatka.insert("nr".to_owned(), json!(nr));
                    klatka.insert("okno".to_owned(), json!(o.nr));
                    klatka.insert("typ".to_owned(), Value::String("image/jpeg".to_owned()));
                    klatka.insert("dane".to_owned(), dane);
                    klatka.insert(
                        "szer_css".to_owned(),
                        meta.and_then(|m| m.get("deviceWidth"))
                            .cloned()
                            .unwrap_or(Value::Null),
                    );
                    klatka.insert(
                        "wys_css".to_owned(),
                        meta.and_then(|m| m.get("deviceHeight"))
                            .cloned()
                            .unwrap_or(Value::Null),
                    );
                    klatka.insert(
                        "czas".to_owned(),
                        json!(zaokraglij_3(czas_epoch())),
                    );
                    let klatka = Value::Object(klatka);
                    let mut czasy: Vec<f64> = Vec::new();
                    if let Some(Value::Array(lista)) = podglad.get("ruch") {
                        for t in lista {
                            if let Some(tf) = t.as_f64() {
                                if teraz - tf < PODGLAD_RUCH {
                                    czasy.push(tf);
                                }
                            }
                        }
                    }
                    czasy.push(teraz);
                    let dlugosc = czasy.len();
                    let klatki = podglad
                        .get("klatki")
                        .and_then(Value::as_f64)
                        .unwrap_or(PODGLAD_KLATKI as f64);
                    let tablica = Value::Array(czasy.iter().map(|t| json!(t)).collect());
                    let tryb_screencast =
                        podglad.get("tryb").and_then(Value::as_str) == Some("screencast");
                    if let Some(obj) = podglad.as_object_mut() {
                        obj.insert("nr".to_owned(), json!(nr));
                        obj.insert("klatka".to_owned(), klatka);
                        obj.insert("ruch".to_owned(), tablica);
                        if tryb_screencast && (dlugosc as f64) >= PODGLAD_RUCH * klatki - 1.0 {
                            obj.insert("tryb".to_owned(), Value::String("zrzuty".to_owned()));
                            obj.insert("ruch".to_owned(), Value::Array(Vec::new()));
                            obj.insert("zrzut".to_owned(), Value::Null);
                            obj.insert("spokoj".to_owned(), json!(teraz));
                            obj.insert("zrzut_czas".to_owned(), json!(teraz));
                            ruch = true;
                        }
                    }
                    self.podglad_zmiana.notify_all();
                }
            }
            let potwierdzenie = podglad
                .get("potwierdzenie")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let klatki = podglad
                .get("klatki")
                .and_then(Value::as_f64)
                .unwrap_or(PODGLAD_KLATKI as f64);
            let kiedy = if potwierdzenie == 0.0 {
                teraz
            } else {
                max_py(teraz, potwierdzenie + 1.0 / klatki)
            };
            if !ruch {
                if let Some(obj) = podglad.as_object_mut() {
                    obj.insert("potwierdzenie".to_owned(), json!(kiedy));
                }
            }
            (teraz, kiedy, ruch)
        };
        let sesja_cdp = sesja.filter(|s| !s.is_empty());
        if ruch {
            self.wyslij_w_tle("Page.stopScreencast", json!({}), sesja_cdp);
            return;
        }
        let session_id = p.get("sessionId").cloned().unwrap_or(Value::Null);
        let opoznienie = kiedy - teraz;
        if opoznienie <= 0.005 {
            self.wyslij_w_tle(
                "Page.screencastFrameAck",
                json!({"sessionId": session_id}),
                sesja_cdp,
            );
        } else {
            let sesja_wlasna = sesja_cdp.map(str::to_owned);
            self.uruchom_w_tle(move |s| {
                sen(opoznienie);
                s.wyslij_w_tle(
                    "Page.screencastFrameAck",
                    json!({"sessionId": session_id}),
                    sesja_wlasna.as_deref(),
                );
            });
        }
    }

    pub(crate) fn wlacz_podglad(&self, okno: &Okno) -> Result<(), BladCdp> {
        let (stare_nr, jakosc, maks) = {
            let mut podglad = zamek(&self.podglad);
            let stare_nr = podglad.get("okno").and_then(jako_nr);
            let jakosc = podglad
                .get("jakosc")
                .cloned()
                .unwrap_or(json!(PODGLAD_JAKOSC));
            let maks = podglad.get("maks").cloned().unwrap_or(json!(PODGLAD_MAKS));
            if let Some(obj) = podglad.as_object_mut() {
                obj.insert("okno".to_owned(), json!(okno.nr));
                obj.insert("tryb".to_owned(), Value::String("screencast".to_owned()));
                obj.insert("ruch".to_owned(), Value::Array(Vec::new()));
                obj.insert("zrzut".to_owned(), Value::Null);
                if stare_nr != Some(okno.nr) {
                    obj.insert("klatka".to_owned(), Value::Null);
                }
            }
            (stare_nr, jakosc, maks)
        };
        let poprzednie = stare_nr.and_then(|nr| self.okno(nr));
        if let Some(poprzednie) = poprzednie {
            if poprzednie.nr != okno.nr {
                let _ = self.b.wyslij(
                    "Page.stopScreencast",
                    json!({}),
                    Some(Value::String(poprzednie.sesja.clone())),
                    Some(5.0),
                    &mut || Ok(()),
                );
            }
        }
        let params = json!({
            "format": "jpeg",
            "quality": jakosc,
            "maxWidth": maks,
            "maxHeight": maks,
            "everyNthFrame": 1
        });
        self.b
            .wyslij(
                "Page.startScreencast",
                params,
                Some(Value::String(okno.sesja.clone())),
                Some(5.0),
                &mut || Ok(()),
            )
            .map(|_| ())
    }

    pub(crate) fn zrzuty_podgladu(&self, okno: &Okno, koniec: f64) -> bool {
        loop {
            let (kiedy, teraz, jakosc, k_okno, k_szer, k_wys) = {
                let mut podglad = zamek(&self.podglad);
                if podglad.get("tryb").and_then(Value::as_str) != Some("zrzuty")
                    || podglad.get("okno").and_then(jako_nr) != Some(okno.nr)
                {
                    return false;
                }
                let teraz = czas();
                let zrzut_czas = podglad
                    .get("zrzut_czas")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                let klatki = podglad
                    .get("klatki")
                    .and_then(Value::as_f64)
                    .unwrap_or(PODGLAD_KLATKI as f64);
                let kiedy = if zrzut_czas == 0.0 {
                    teraz
                } else {
                    max_py(teraz, zrzut_czas + 1.0 / klatki)
                };
                if kiedy > koniec {
                    return false;
                }
                if let Some(obj) = podglad.as_object_mut() {
                    obj.insert("zrzut_czas".to_owned(), json!(kiedy));
                }
                let jakosc = podglad
                    .get("jakosc")
                    .cloned()
                    .unwrap_or(json!(PODGLAD_JAKOSC));
                let klatka = podglad.get("klatka").filter(|v| prawda(v));
                let k_okno = klatka
                    .and_then(|k| k.get("okno"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let k_szer = klatka.and_then(|k| k.get("szer_css")).cloned();
                let k_wys = klatka.and_then(|k| k.get("wys_css")).cloned();
                (kiedy, teraz, jakosc, k_okno, k_szer, k_wys)
            };
            sen(kiedy - teraz);
            let odp = match self.b.wyslij(
                "Page.captureScreenshot",
                json!({"format": "jpeg", "quality": jakosc, "optimizeForSpeed": true}),
                Some(Value::String(okno.sesja.clone())),
                Some(10.0),
                &mut || Ok(()),
            ) {
                Ok(v) => v,
                Err(_) => return false,
            };
            let dane = match odp {
                Value::Object(mut mapa) => match mapa.remove("data") {
                    Some(v) => v,
                    None => return false,
                },
                _ => return false,
            };
            let (sz_val, wy_val) = if k_okno.as_ref().and_then(jako_nr) == Some(okno.nr)
                && k_szer.as_ref().map(prawda).unwrap_or(false)
            {
                match (k_szer, k_wys) {
                    (Some(sz), Some(wy)) => (sz, wy),
                    _ => return false,
                }
            } else {
                let (sz, wy) = self.zmierz(okno);
                (json!(sz), json!(wy))
            };
            let teraz = czas();
            let kontynuuj = {
                let mut podglad = zamek(&self.podglad);
                if podglad.get("tryb").and_then(Value::as_str) != Some("zrzuty")
                    || podglad.get("okno").and_then(jako_nr) != Some(okno.nr)
                {
                    return false;
                }
                if podglad.get("zrzut") != Some(&dane) {
                    let nr = podglad.get("nr").and_then(jako_i64_val).unwrap_or(0) + 1;
                    let zrzut_val = dane;
                    let mut klatka = Map::new();
                    klatka.insert("nr".to_owned(), json!(nr));
                    klatka.insert("okno".to_owned(), json!(okno.nr));
                    klatka.insert("typ".to_owned(), Value::String("image/jpeg".to_owned()));
                    klatka.insert("dane".to_owned(), zrzut_val.clone());
                    klatka.insert("szer_css".to_owned(), sz_val);
                    klatka.insert("wys_css".to_owned(), wy_val);
                    klatka.insert(
                        "czas".to_owned(),
                        json!(zaokraglij_3(czas_epoch())),
                    );
                    let klatka = Value::Object(klatka);
                    if let Some(obj) = podglad.as_object_mut() {
                        obj.insert("zrzut".to_owned(), zrzut_val);
                        obj.insert("spokoj".to_owned(), json!(teraz));
                        obj.insert("nr".to_owned(), json!(nr));
                        obj.insert("klatka".to_owned(), klatka);
                    }
                    self.podglad_zmiana.notify_all();
                    return true;
                }
                let spokoj = podglad
                    .get("spokoj")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                teraz - spokoj < PODGLAD_SPOKOJ
            };
            if kontynuuj {
                continue;
            }
            let _ = self.wlacz_podglad(okno);
            return false;
        }
    }

    pub(crate) fn zatrzymaj_podglad(&self) {
        let nr = {
            let mut podglad = zamek(&self.podglad);
            let nr = podglad.get("okno").and_then(jako_nr);
            if let Some(obj) = podglad.as_object_mut() {
                obj.insert("okno".to_owned(), Value::Null);
                obj.insert("klatka".to_owned(), Value::Null);
                obj.insert("tryb".to_owned(), Value::String("screencast".to_owned()));
                obj.insert("ruch".to_owned(), Value::Array(Vec::new()));
                obj.insert("zrzut".to_owned(), Value::Null);
            }
            nr
        };
        if let Some(okno) = nr.and_then(|n| self.okno(n)) {
            let _ = self.b.wyslij(
                "Page.stopScreencast",
                json!({}),
                Some(Value::String(okno.sesja.clone())),
                Some(5.0),
                &mut || Ok(()),
            );
        }
    }

    pub(crate) fn podglad_wlaczony(&self) -> bool {
        let podglad = zamek(&self.podglad);
        podglad
            .get("okno")
            .map(|v| !v.is_null())
            .unwrap_or(false)
    }

    pub(crate) fn podglad_bezczynny(&self) {
        let (wlaczony, cisza) = {
            let podglad = zamek(&self.podglad);
            let wlaczony = podglad
                .get("okno")
                .map(|v| !v.is_null())
                .unwrap_or(false);
            let pytanie = podglad
                .get("pytanie")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            (wlaczony, czas() - pytanie)
        };
        if wlaczony && cisza > PODGLAD_BEZCZYNNOSC {
            self.zatrzymaj_podglad();
        }
    }

    pub(crate) fn strony(&self) -> Vec<Okno> {
        self.okna()
            .into_iter()
            .filter(|o| {
                let d = o.stan();
                !puste_adresy(&d.url)
            })
            .collect()
    }

    pub(crate) fn zaparkuj(&self) -> usize {
        let mut ile = 0usize;
        for okno in self.strony() {
            if ma_dialog(&okno) {
                if let Err(e) = self.obsluz_dialog(&okno, false) {
                    self.log(format!(
                        "sterownik: karta {} nie przeszła na pustą stronę ({})",
                        okno.nr,
                        przyciety(&tekst_bledu(&e), 100)
                    ));
                    continue;
                }
            }
            let przejscie = match self.b.nadaj(
                "Page.navigate",
                json!({"url": "about:blank"}),
                Some(Value::String(okno.sesja.clone())),
                &mut || Ok(()),
            ) {
                Ok(o) => o,
                Err(e) => {
                    self.log(format!(
                        "sterownik: karta {} nie przeszła na pustą stronę ({})",
                        okno.nr,
                        przyciety(&tekst_cdp(&e), 100)
                    ));
                    continue;
                }
            };
            let koniec = czas() + CZAS_POSTOJU;
            let mut blad: Option<String> = None;
            loop {
                let gotowe = match przejscie.gotowe(0.2, &mut || Ok(())) {
                    Ok(g) => g,
                    Err(e) => {
                        blad = Some(tekst_cdp(&e));
                        break;
                    }
                };
                if gotowe || czas() >= koniec {
                    break;
                }
                if ma_dialog(&okno) {
                    if let Err(e) = self.obsluz_dialog(&okno, true) {
                        blad = Some(tekst_bledu(&e));
                        break;
                    }
                }
            }
            if let Some(tekst) = blad {
                self.log(format!(
                    "sterownik: karta {} nie przeszła na pustą stronę ({})",
                    okno.nr,
                    przyciety(&tekst, 100)
                ));
                continue;
            }
            if let Err(e) = przejscie.wynik(0.5, &mut || Ok(())) {
                self.log(format!(
                    "sterownik: karta {} nie przeszła na pustą stronę ({})",
                    okno.nr,
                    przyciety(&tekst_cdp(&e), 100)
                ));
                continue;
            }
            {
                let mut d = okno.stan();
                d.url = "about:blank".to_owned();
                d.tytul.clear();
            }
            ile += 1;
        }
        ile
    }

    pub(crate) fn karty(&self) -> Vec<Value> {
        let mut wynik = Vec::new();
        for o in self.strony() {
            let (url, tytul) = {
                let d = o.stan();
                (d.url.clone(), d.tytul.clone())
            };
            let (scheme, _) = podziel_url(&url);
            if scheme == "http" || scheme == "https" {
                wynik.push(json!({"url": url, "tytul": tytul}));
                if wynik.len() >= MAKS_KART_PRZYWRACANYCH {
                    break;
                }
            }
        }
        wynik
    }

    pub(crate) fn przywroc(&self, karty: &[Value]) -> usize {
        let mut adresy: Vec<String> = Vec::new();
        for k in karty {
            if k.is_object() {
                let url = tekst_lub_pusty(k.get("url"));
                let (scheme, _) = podziel_url(&url);
                if scheme == "http" || scheme == "https" {
                    adresy.push(url);
                    if adresy.len() >= MAKS_KART_PRZYWRACANYCH {
                        break;
                    }
                }
            }
        }
        if adresy.is_empty() {
            return 0;
        }
        let puste: Vec<Okno> = self
            .okna()
            .into_iter()
            .filter(|o| {
                let d = o.stan();
                puste_adresy(&d.url) && d.gotowe
            })
            .collect();
        let mut ile = 0usize;
        if let Some(pierwsze) = puste.first() {
            let pierwszy_adres = adresy[0].clone();
            match self.b.wyslij(
                "Page.navigate",
                json!({"url": pierwszy_adres}),
                Some(Value::String(pierwsze.sesja.clone())),
                Some(CZAS_NAWIGACJI),
                &mut || Ok(()),
            ) {
                Ok(_) => {
                    {
                        let mut stan = self.stan();
                        stan.aktywne = Some(pierwsze.nr);
                    }
                    ile = 1;
                    adresy.remove(0);
                }
                Err(e) => {
                    self.log(format!(
                        "sterownik: karta {} nie wróciła pod zapisany adres ({})",
                        pierwsze.nr,
                        przyciety(&tekst_cdp(&e), 100)
                    ));
                }
            }
        }
        if !adresy.is_empty() {
            let args = json!({"urls": &adresy});
            if let Ok(odp) = self.launch_app(&args, None) {
                if let Some(nowe) = odp
                    .get("structuredContent")
                    .and_then(|sc| sc.get("windows"))
                    .and_then(Value::as_array)
                {
                    ile += nowe
                        .iter()
                        .filter(|o| {
                            o.get("url")
                                .and_then(Value::as_str)
                                .map(|u| adresy.iter().any(|a| a == u))
                                .unwrap_or(false)
                        })
                        .count();
                }
            }
        }
        ile
    }

    pub(crate) fn opis_klatki(&self, k: Value, okno: &Okno) -> Value {
        let (tytul, url) = {
            let d = okno.stan();
            (d.tytul.clone(), d.url.clone())
        };
        let okna = self.okna();
        let mut lista = Vec::with_capacity(okna.len());
        for o in okna {
            let (t, u) = {
                let d = o.stan();
                (d.tytul.clone(), d.url.clone())
            };
            lista.push(json!({"window_id": o.nr, "title": t, "url": u}));
        }
        let mut wynik = match k {
            Value::Object(mapa) => mapa,
            _ => Map::new(),
        };
        wynik.insert("aktywne".to_owned(), json!(okno.nr));
        wynik.insert("tytul".to_owned(), Value::String(tytul));
        wynik.insert("url".to_owned(), Value::String(url));
        wynik.insert("okna".to_owned(), Value::Array(lista));
        let dialog = {
            let d = okno.stan();
            d.dialog.clone()
        };
        if let Some(d) = dialog.as_ref().filter(|v| prawda(v)) {
            let mut mapa = Map::new();
            for klucz in ["typ", "wiadomosc", "domyslny"] {
                let v = d.get(klucz).cloned().unwrap_or(Value::Null);
                mapa.insert(klucz.to_owned(), v);
            }
            wynik.insert("dialog".to_owned(), Value::Object(mapa));
        }
        let wybor = {
            let d = okno.stan();
            d.wybor_wlasciciela.clone()
        };
        if let Some(w) = wybor.as_ref().filter(|v| prawda(v)) {
            if let Some(czas_w) = w.get("czas").and_then(Value::as_f64) {
                if czas() - czas_w < 300.0 {
                    let tryb = w.get("tryb").cloned().unwrap_or(Value::Null);
                    wynik.insert("wybor_pliku".to_owned(), json!({"tryb": tryb}));
                }
            }
        }
        Value::Object(wynik)
    }

    pub(crate) fn podglad(
        &self,
        po: Option<u64>,
        czekaj: f64,
        jakosc: Option<i64>,
        maks: Option<i64>,
        klatki: Option<i64>,
    ) -> Wynik<Value> {
        let okno = match self.aktywne_okno(None).and_then(|nr| self.okno(nr)) {
            Some(o) => o,
            None => return Ok(Value::Null),
        };
        let (biezace_nr, zmiana) = {
            let mut podglad = zamek(&self.podglad);
            let teraz = czas();
            let mut zmiana = false;
            if let Some(j) = jakosc {
                if (10..=95).contains(&j) {
                    if podglad.get("jakosc").and_then(jako_i64_val) != Some(j) {
                        zmiana = true;
                    }
                    if let Some(obj) = podglad.as_object_mut() {
                        obj.insert("jakosc".to_owned(), json!(j));
                    }
                }
            }
            if let Some(m) = maks {
                if (200..=4096).contains(&m) {
                    if podglad.get("maks").and_then(jako_i64_val) != Some(m) {
                        zmiana = true;
                    }
                    if let Some(obj) = podglad.as_object_mut() {
                        obj.insert("maks".to_owned(), json!(m));
                    }
                }
            }
            if let Some(k) = klatki {
                if k >= 1 && k <= PODGLAD_KLATKI_MAKS as i64 {
                    if let Some(obj) = podglad.as_object_mut() {
                        obj.insert("klatki".to_owned(), json!(k));
                    }
                }
            }
            if let Some(obj) = podglad.as_object_mut() {
                obj.insert("pytanie".to_owned(), json!(teraz));
            }
            let biezace_nr = podglad.get("okno").and_then(jako_nr);
            (biezace_nr, zmiana)
        };
        if biezace_nr != Some(okno.nr) || zmiana {
            if let Err(e) = self.wlacz_podglad(&okno) {
                self.log(format!(
                    "sterownik: podgląd się nie włączył ({}); zrzut zamiast klatki",
                    przyciety(&tekst_cdp(&e), 100)
                ));
            }
        }
        let czekaj = {
            let w = if czekaj == 0.0 { 0.0 } else { czekaj };
            max_py(0.0, min_py(w, 10.0))
        };
        let koniec = czas() + czekaj;
        let (mut k_ma_okno, mut k_nr, mut k_opis, mut nowa) = {
            let mut podglad = zamek(&self.podglad);
            loop {
                let klatka = podglad.get("klatka");
                let k_okno = klatka.and_then(|k| k.get("okno")).and_then(jako_nr);
                let k_nr_val = klatka
                    .and_then(|k| k.get("nr"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let ma_okno = klatka.map(|k| !k.is_null()).unwrap_or(false)
                    && k_okno == Some(okno.nr);
                let nowa_teraz = ma_okno
                    && match po {
                        None => true,
                        Some(p) => jako_nr(&k_nr_val).map(|nr| nr > p).unwrap_or(false),
                    };
                let zostalo = koniec - czas();
                let tryb_zrzuty = podglad.get("tryb").and_then(Value::as_str) == Some("zrzuty");
                if nowa_teraz || !(zostalo > 0.0) || tryb_zrzuty {
                    let k_opis = if nowa_teraz {
                        podglad.get("klatka").cloned()
                    } else {
                        None
                    };
                    break (ma_okno, k_nr_val, k_opis, nowa_teraz);
                }
                let (g, _) = self
                    .podglad_zmiana
                    .wait_timeout(podglad, Duration::from_secs_f64(zostalo))
                    .unwrap_or_else(|e| e.into_inner());
                podglad = g;
            }
        };
        if !nowa && self.zrzuty_podgladu(&okno, koniec) {
            let podglad = zamek(&self.podglad);
            let klatka = podglad.get("klatka");
            let k_okno = klatka.and_then(|k| k.get("okno")).and_then(jako_nr);
            let k_nr_val = klatka
                .and_then(|k| k.get("nr"))
                .cloned()
                .unwrap_or(Value::Null);
            k_ma_okno = klatka.map(|k| !k.is_null()).unwrap_or(false)
                && k_okno == Some(okno.nr);
            k_nr = k_nr_val;
            nowa = k_ma_okno
                && match po {
                    None => true,
                    Some(p) => jako_nr(&k_nr).map(|nr| nr > p).unwrap_or(false),
                };
            k_opis = if nowa { klatka.cloned() } else { None };
        }
        if nowa {
            if let Some(k) = k_opis {
                return Ok(self.opis_klatki(k, &okno));
            }
        }
        if k_ma_okno {
            let mut wynik = Map::new();
            wynik.insert("nr".to_owned(), k_nr);
            wynik.insert("okno".to_owned(), json!(okno.nr));
            wynik.insert("bez_zmian".to_owned(), Value::Bool(true));
            wynik.insert("aktywne".to_owned(), json!(okno.nr));
            let dialog = {
                let d = okno.stan();
                d.dialog.clone()
            };
            if let Some(d) = dialog.as_ref().filter(|v| prawda(v)) {
                wynik.insert(
                    "dialog".to_owned(),
                    json!({
                        "typ": d.get("typ").cloned().unwrap_or(Value::Null),
                        "wiadomosc": d.get("wiadomosc").cloned().unwrap_or(Value::Null)
                    }),
                );
            }
            return Ok(Value::Object(wynik));
        }
        let ma_dialog = {
            let d = okno.stan();
            d.dialog.as_ref().map(prawda).unwrap_or(false)
        };
        if ma_dialog {
            return Ok(self.opis_klatki(
                json!({"nr": 0, "okno": okno.nr, "typ": Value::Null, "dane": Value::Null}),
                &okno,
            ));
        }
        let odp = match self.b.wyslij(
            "Page.captureScreenshot",
            json!({"format": "jpeg", "quality": PODGLAD_JAKOSC}),
            Some(Value::String(okno.sesja.clone())),
            Some(10.0),
            &mut || Ok(()),
        ) {
            Ok(v) => v,
            Err(_) => return Ok(Value::Null),
        };
        let dane = match odp {
            Value::Object(mut mapa) => match mapa.remove("data") {
                Some(v) => v,
                None => return Ok(Value::Null),
            },
            _ => return Ok(Value::Null),
        };
        let (sz, wy) = self.zmierz(&okno);
        let mut klatka = Map::new();
        klatka.insert("nr".to_owned(), json!(0));
        klatka.insert("okno".to_owned(), json!(okno.nr));
        klatka.insert("typ".to_owned(), Value::String("image/jpeg".to_owned()));
        klatka.insert("dane".to_owned(), dane);
        klatka.insert("szer_css".to_owned(), json!(sz));
        klatka.insert("wys_css".to_owned(), json!(wy));
        klatka.insert(
            "czas".to_owned(),
            json!(zaokraglij_3(czas_epoch())),
        );
        Ok(self.opis_klatki(Value::Object(klatka), &okno))
    }
}
