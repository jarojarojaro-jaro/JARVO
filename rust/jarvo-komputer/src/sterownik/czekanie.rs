use super::*;

use jarvo_rdzen::system::py_strip;

struct Klasa {
    negacja: bool,
    zakresy: Vec<(char, char)>,
    znaki: Vec<char>,
}

impl Klasa {
    fn pasuje(&self, c: char) -> bool {
        let jest = self.znaki.iter().any(|x| *x == c)
            || self
                .zakresy
                .iter()
                .any(|(a, b)| c >= *a && c <= *b);
        if self.negacja {
            !jest
        } else {
            jest
        }
    }
}

enum WzorToken {
    Gwiazda,
    Znak,
    Literal(char),
    Klasa(Klasa),
}

fn tokeny_wzorca(pat: &str) -> Vec<WzorToken> {
    let p: Vec<char> = pat.chars().collect();
    let n = p.len();
    let mut out: Vec<WzorToken> = Vec::new();
    let mut i = 0;
    while i < n {
        let c = p[i];
        i += 1;
        match c {
            '*' => {
                while i < n && p[i] == '*' {
                    i += 1;
                }
                if !matches!(out.last(), Some(WzorToken::Gwiazda)) {
                    out.push(WzorToken::Gwiazda);
                }
            }
            '?' => out.push(WzorToken::Znak),
            '[' => {
                let start = i;
                let mut j = i;
                if j < n && p[j] == '!' {
                    j += 1;
                }
                if j < n && p[j] == ']' {
                    j += 1;
                }
                while j < n && p[j] != ']' {
                    j += 1;
                }
                if j >= n {
                    out.push(WzorToken::Literal('['));
                } else {
                    let stuff: Vec<char> = p[start..j].to_vec();
                    let mut negacja = false;
                    let mut znaki: Vec<char> = Vec::new();
                    let mut zakresy: Vec<(char, char)> = Vec::new();
                    let mut pusta = false;
                    let mut dowolny = false;
                    if !stuff.contains(&'-') {
                        if stuff.is_empty() {
                            pusta = true;
                        } else if stuff.len() == 1 && stuff[0] == '!' {
                            dowolny = true;
                        } else {
                            let mut chars = stuff.clone();
                            if chars.first() == Some(&'!') {
                                negacja = true;
                                chars.remove(0);
                            }
                            znaki = chars;
                        }
                    } else {
                        let mut chunks: Vec<Vec<char>> = Vec::new();
                        let mut ii = start;
                        let mut k = if p[start] == '!' { start + 2 } else { start + 1 };
                        loop {
                            let mut znalezione: Option<usize> = None;
                            let mut idx = k;
                            while idx < j {
                                if p[idx] == '-' {
                                    znalezione = Some(idx);
                                    break;
                                }
                                idx += 1;
                            }
                            let Some(kpos) = znalezione else {
                                break;
                            };
                            chunks.push(p[ii..kpos].to_vec());
                            ii = kpos + 1;
                            k = kpos + 3;
                        }
                        let chunk: Vec<char> = p[ii..j].to_vec();
                        if !chunk.is_empty() {
                            chunks.push(chunk);
                        } else if let Some(ostatni) = chunks.last_mut() {
                            ostatni.push('-');
                        }
                        let mut idx = chunks.len();
                        while idx > 1 {
                            idx -= 1;
                            let prev_last = chunks[idx - 1].last().copied();
                            let cur_first = chunks[idx].first().copied();
                            if let (Some(a), Some(b)) = (prev_last, cur_first) {
                                if a > b {
                                    let mut nowy =
                                        chunks[idx - 1][..chunks[idx - 1].len() - 1].to_vec();
                                    nowy.extend_from_slice(&chunks[idx][1..]);
                                    chunks[idx - 1] = nowy;
                                    chunks.remove(idx);
                                }
                            }
                        }
                        if let Some(first) = chunks.first_mut() {
                            if first.first() == Some(&'!') {
                                negacja = true;
                                first.remove(0);
                            }
                        }
                        let ile_ch = chunks.len();
                        for (ci, ch) in chunks.iter().enumerate() {
                            if ch.is_empty() {
                                continue;
                            }
                            if ci + 1 < ile_ch {
                                for &x in &ch[..ch.len() - 1] {
                                    znaki.push(x);
                                }
                                let start_ch = ch[ch.len() - 1];
                                if let Some(end_ch) = chunks[ci + 1].first().copied() {
                                    if start_ch <= end_ch {
                                        zakresy.push((start_ch, end_ch));
                                    }
                                }
                            } else if ci == 0 {
                                znaki.extend_from_slice(ch);
                            } else if ch.len() > 1 {
                                znaki.extend_from_slice(&ch[1..]);
                            }
                        }
                    }
                    if pusta {
                        out.push(WzorToken::Klasa(Klasa {
                            negacja: false,
                            zakresy: Vec::new(),
                            znaki: Vec::new(),
                        }));
                    } else if dowolny {
                        out.push(WzorToken::Znak);
                    } else {
                        out.push(WzorToken::Klasa(Klasa {
                            negacja,
                            zakresy,
                            znaki,
                        }));
                    }
                    i = j + 1;
                }
            }
            _ => out.push(WzorToken::Literal(c)),
        }
    }
    out
}

fn fnmatchcase(name: &str, pat: &str) -> bool {
    let tokeny = tokeny_wzorca(pat);
    let znaki: Vec<char> = name.chars().collect();
    let n = znaki.len();
    let mut dp = vec![false; n + 1];
    dp[0] = true;
    for tok in tokeny {
        let mut ndp = vec![false; n + 1];
        match tok {
            WzorToken::Gwiazda => {
                let mut widziane = false;
                for i in 0..=n {
                    if dp[i] {
                        widziane = true;
                    }
                    ndp[i] = widziane;
                }
            }
            WzorToken::Znak => {
                for i in 1..=n {
                    if dp[i - 1] {
                        ndp[i] = true;
                    }
                }
            }
            WzorToken::Literal(c) => {
                for i in 1..=n {
                    if dp[i - 1] && znaki[i - 1] == c {
                        ndp[i] = true;
                    }
                }
            }
            WzorToken::Klasa(k) => {
                for i in 1..=n {
                    if dp[i - 1] && k.pasuje(znaki[i - 1]) {
                        ndp[i] = true;
                    }
                }
            }
        }
        dp = ndp;
    }
    dp[n]
}

pub(crate) fn pasuje_adres(url: &str, wzor: &str) -> bool {
    let url = url.to_lowercase();
    let wzor = wzor.to_lowercase();
    if wzor.contains('*') {
        fnmatchcase(&url, &wzor)
    } else {
        url.contains(wzor.as_str())
    }
}

/// (tekst, zniknięcie, adres, limit w s) z argumentów wait_for; Blad przy złej formie. Limit ponad
/// CZEKANIE_WARUNKU_MAKS s jest przycinany.
pub(crate) fn warunek(args: &Value) -> Wynik<(String, bool, String, f64)> {
    let tekst = match args.get("text") {
        Some(Value::String(s)) => przyciety(&napis(s), MAKS_NAPIS),
        _ => String::new(),
    };
    let adres = match args.get("url") {
        Some(Value::String(s)) => przyciety(py_strip(s), 500),
        _ => String::new(),
    };
    let znika = match args.get("gone") {
        None => false,
        Some(Value::Bool(b)) => *b,
        Some(_) => {
            return Err(Blad::nowy(
                "warunek",
                "wait_for: `gone` to true albo false",
            ))
        }
    };
    if tekst.is_empty() == adres.is_empty() {
        return Err(Blad::nowy(
            "warunek",
            "wait_for: podaj `text` (z `gone: true`: czekaj, aż zniknie) albo `url`",
        ));
    }
    if znika && tekst.is_empty() {
        return Err(Blad::nowy("warunek", "wait_for: `gone` tylko z `text`"));
    }
    let maks_ms = (CZEKANIE_WARUNKU_MAKS * 1000.0) as i64;
    let blad_ms = || {
        Blad::nowy(
            "warunek",
            format!(
                "wait_for: `timeout_ms` to liczba milisekund (najwyżej {})",
                maks_ms
            ),
        )
    };
    match args.get("timeout_ms") {
        None | Some(Value::Null) => Ok((tekst, znika, adres, CZEKANIE_WARUNKU)),
        Some(Value::Bool(_)) => Err(blad_ms()),
        Some(Value::Number(n)) => {
            let f = n.as_f64().unwrap_or(0.0);
            if f < 0.0 {
                return Err(blad_ms());
            }
            Ok((
                tekst,
                znika,
                adres,
                (f / 1000.0).min(CZEKANIE_WARUNKU_MAKS),
            ))
        }
        Some(_) => Err(blad_ms()),
    }
}

impl Sterownik {
    /// Zmiany DOM głównej ramki od założenia obserwatora (JS_CISZA); None, gdy strona nie odpowiada (ładuje się,
    /// okno JavaScript).
    pub(crate) fn cisza(&self, okno: &Okno, zeruj: bool) -> Option<Value> {
        for _ in 0..2 {
            let wynik = match self.swiat(okno, &okno.sesja, None) {
                Ok(ctx) => {
                    let params = json!({
                        "functionDeclaration": JS_CISZA,
                        "executionContextId": ctx,
                        "arguments": [{"value": zeruj}],
                        "returnByValue": true
                    });
                    self.cdp_czas(&okno.sesja, "Runtime.callFunctionOn", params, 1.0)
                        .ok()
                }
                Err(_) => None,
            };
            if let Some(w) = wynik {
                if !w
                    .get("exceptionDetails")
                    .map(prawda)
                    .unwrap_or(false)
                {
                    let val = w
                        .get("result")
                        .and_then(|r| r.get("value"))
                        .cloned();
                    return val.filter(|v| !v.is_null());
                }
            }
            let sesja = okno.sesja.clone();
            {
                let mut d = okno.stan();
                d.swiaty.retain(|k, _| k.0.as_str() != sesja.as_str());
            }
        }
        None
    }

    /// Czekanie po działaniu, aż strona się uspokoi: główna ramka nie ładuje się, żądania fetch, XHR i dokumentu
    /// zaczęte od działania się skończyły, od ostatniej zmiany DOM minęło CISZA s, a gdy działanie nie ruszyło DOM,
    /// co najmniej CZEKANIE_BEZ_ZMIAN s; najwyżej CZEKANIE_MAKS s, a gdy działanie zmieniło adres (przejście
    /// w skrypcie strony) i jego żądania trwają, najwyżej CZEKANIE_SIECI_MAKS s. Okno JavaScript i wybór pliku
    /// kończą czekanie od razu.
    pub(crate) fn uspokoj(&self, okno: &Okno) {
        let start = czas();
        let (od, stary_adres) = {
            let d = okno.stan();
            let przed_czas = d
                .przed
                .get("czas")
                .and_then(Value::as_f64)
                .unwrap_or(start);
            let od = start.min(przed_czas);
            let stary_adres = match d.stan.as_ref() {
                Some(v) if prawda(v) => v
                    .get("url")
                    .filter(|u| !u.is_null())
                    .cloned(),
                _ => None,
            };
            (od, stary_adres)
        };
        loop {
            let (dialog, wybor) = {
                let d = okno.stan();
                (
                    d.dialog.as_ref().map(prawda).unwrap_or(false),
                    d.wybor_pliku.as_ref().map(prawda).unwrap_or(false),
                )
            };
            if dialog || wybor {
                return;
            }
            let teraz = czas();
            let (siec_wart, url_teraz) = {
                let d = okno.stan();
                (
                    d.siec.values().copied().collect::<Vec<f64>>(),
                    d.url.clone(),
                )
            };
            let siec = siec_wart.iter().any(|t| *t >= od);
            let zmiana_adresu = match &stary_adres {
                Some(Value::String(s)) => url_teraz.as_str() != s.as_str(),
                Some(_) => true,
                None => false,
            };
            let limit = if siec && zmiana_adresu {
                CZEKANIE_SIECI_MAKS
            } else {
                CZEKANIE_MAKS
            };
            if teraz - start >= limit {
                return;
            }
            let laduje = { okno.stan().laduje };
            if laduje != 0.0 && teraz - laduje < 10.0 {
                std::thread::sleep(Duration::from_secs_f64(0.05));
                continue;
            }
            let c = self.cisza(okno, false);
            if !siec {
                if let Some(cv) = c.as_ref().filter(|v| prawda(*v)) {
                    let stan_c = cv.get("stan").and_then(Value::as_str);
                    let cisza_ms = cv.get("cisza").and_then(Value::as_f64).unwrap_or(0.0);
                    let n = cv.get("n").map(prawda).unwrap_or(false);
                    let nowy = cv.get("nowy").map(prawda).unwrap_or(false);
                    if stan_c != Some("loading")
                        && cisza_ms >= CISZA * 1000.0
                        && (n || nowy || teraz - start >= CZEKANIE_BEZ_ZMIAN)
                    {
                        return;
                    }
                }
            }
            std::thread::sleep(Duration::from_secs_f64(0.05));
        }
    }

    /// Czy tekst jest na stronie karty (każda ramka, także z innego procesu; tylko to, co strona rysuje) albo
    /// w otwartym oknie JavaScript; None, gdy żadnej ramki nie dało się odczytać (strona się ładuje). `js`:
    /// JS_JEST_WZORZEC sprawdza wyrażenie zamiast tekstu (wtedy okno JavaScript pomija wołający: jest_wzorzec).
    pub(crate) fn jest_tekst(&self, okno: &Okno, tekst: &str, js: &str) -> Option<bool> {
        let dialog = { okno.stan().dialog.clone() };
        if let Some(dv) = dialog.as_ref().filter(|v| prawda(*v)) {
            let wiad = tekst_lub_pusty(dv.get("wiadomosc"));
            let szukany = napis(&tekst.to_lowercase());
            let w_wiad = napis(&wiad.to_lowercase());
            return Some(w_wiad.contains(szukany.as_str()));
        }
        let ramki = self.ramki_okna(okno);
        let mut odczytane = false;
        for r in ramki {
            let sesja = r
                .get("sesja")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let ramka = r
                .get("ramka")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned();
            let ctx = match self.swiat(okno, &sesja, Some(ramka.as_str())) {
                Ok(c) => c,
                Err(_) => {
                    let mut d = okno.stan();
                    let _ = d.swiaty.remove(&(sesja.clone(), ramka.clone()));
                    continue;
                }
            };
            let params = json!({
                "functionDeclaration": js,
                "executionContextId": ctx,
                "arguments": [{"value": tekst}],
                "returnByValue": true
            });
            let w = match self.cdp_czas(&sesja, "Runtime.callFunctionOn", params, 2.0) {
                Ok(v) => v,
                Err(_) => {
                    let mut d = okno.stan();
                    let _ = d.swiaty.remove(&(sesja.clone(), ramka.clone()));
                    continue;
                }
            };
            if w.get("exceptionDetails").map(prawda).unwrap_or(false) {
                continue;
            }
            odczytane = true;
            if matches!(
                w.get("result").and_then(|r| r.get("value")),
                Some(Value::Bool(true))
            ) {
                return Some(true);
            }
        }
        if odczytane {
            Some(false)
        } else {
            None
        }
    }

    /// Czy tekst strony karty `nr` (każda ramka) pasuje do wyrażenia `wzorzec` (zasady: nieudana weryfikacja
    /// „jestem człowiekiem”); karta nieczytelna albo pod oknem JavaScript: False.
    pub(crate) fn jest_wzorzec(&self, nr: u64, wzorzec: &str) -> bool {
        let Some(okno) = self.okno(nr) else {
            return false;
        };
        let ma_dialog = {
            okno.stan()
                .dialog
                .as_ref()
                .map(prawda)
                .unwrap_or(false)
        };
        if ma_dialog {
            return false;
        }
        self.jest_tekst(&okno, wzorzec, JS_JEST_WZORZEC)
            .unwrap_or(false)
    }

    /// Warunek wait_for sprawdzany w sterowniku co CO_ILE_WARUNEK s, najwyżej `limit` s: (spełniony, ile s,
    /// opis wyniku). Okno JavaScript kończy czekanie (strona stoi, dopóki ktoś go nie zamknie).
    pub(crate) fn czekaj(
        &self,
        okno: &Okno,
        tekst: &str,
        znika: bool,
        adres: &str,
        limit: f64,
    ) -> (bool, f64, String) {
        let start = czas();
        loop {
            let jest = if !adres.is_empty() {
                self.odswiez_tytul(okno);
                let url = { okno.stan().url.clone() };
                pasuje_adres(&url, adres)
            } else {
                let t = self.jest_tekst(okno, tekst, JS_JEST_TEKST);
                matches!(t, Some(v) if v != znika)
            };
            let ile = czas() - start;
            if jest {
                if !adres.is_empty() {
                    let url = { okno.stan().url.clone() };
                    let bez = self.bez_hasla(&url);
                    return (
                        true,
                        ile,
                        format!(
                            "adres karty pasuje do „{}” ({})",
                            przyciety(adres, 80),
                            przyciety(&bez, 120)
                        ),
                    );
                }
                let opis = if znika {
                    format!("tekstu „{}” nie ma na stronie", przyciety(tekst, 60))
                } else {
                    format!("tekst „{}” jest na stronie", przyciety(tekst, 60))
                };
                return (true, ile, opis);
            }
            let dialog = {
                okno.stan()
                    .dialog
                    .as_ref()
                    .map(prawda)
                    .unwrap_or(false)
            };
            let po_limicie = ile >= limit;
            let zgubione = if !dialog && !po_limicie {
                self.okno(okno.nr).is_none()
            } else {
                false
            };
            if dialog || po_limicie || zgubione {
                let mut opis = if !adres.is_empty() {
                    let url = { okno.stan().url.clone() };
                    let bez = self.bez_hasla(&url);
                    format!(
                        "adres karty ({}) nie pasuje do „{}”",
                        przyciety(&bez, 120),
                        przyciety(adres, 80)
                    )
                } else if znika {
                    format!(
                        "tekst „{}” nadal jest na stronie",
                        przyciety(tekst, 60)
                    )
                } else {
                    format!("tekstu „{}” nie ma na stronie", przyciety(tekst, 60))
                };
                if dialog {
                    opis.push_str("; strona czeka na okno JavaScript (zrób get_window_state)");
                }
                return (false, ile, opis);
            }
            std::thread::sleep(Duration::from_secs_f64(CO_ILE_WARUNEK));
        }
    }

    /// Czekanie na warunek w sterowniku, bez kolejnych wywołań modelu: tekst na stronie (`text`), jego zniknięcie
    /// (`gone: true`) albo adres karty (`url`: fragment albo wzór z `*`); `timeout_ms` domyślnie CZEKANIE_WARUNKU s,
    /// najwyżej CZEKANIE_WARUNKU_MAKS s. Niespełniony w czasie: błąd `czas_minal` z tym, co jest.
    pub(crate) fn wait_for(&self, args: &Value) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        let (tekst, znika, adres, limit) = warunek(args)?;
        let (ok, ile, opis) = self.czekaj(&okno, &tekst, znika, &adres, limit);
        let url_raw = { okno.stan().url.clone() };
        let url = self.bez_hasla(&url_raw);
        let waited_ms = round_py(ile * 1000.0);
        if ok {
            let tekst_wyn = format!("wait_for: {} (po {:.1} s)", opis, ile);
            let mut dane = Map::new();
            dane.insert("met".to_owned(), Value::Bool(true));
            dane.insert("waited_ms".to_owned(), json!(waited_ms));
            dane.insert("window_id".to_owned(), json!(okno.nr));
            dane.insert("url".to_owned(), Value::String(url));
            Ok(wynik(tekst_wyn, Value::Object(dane)))
        } else {
            let tekst_wyn = format!("wait_for: po {:.1} s {}", ile, opis);
            let mut dane = Map::new();
            dane.insert("met".to_owned(), Value::Bool(false));
            dane.insert("waited_ms".to_owned(), json!(waited_ms));
            dane.insert("window_id".to_owned(), json!(okno.nr));
            dane.insert("url".to_owned(), Value::String(url));
            Ok(blad("czas_minal", tekst_wyn, Value::Object(dane)))
        }
    }
}
