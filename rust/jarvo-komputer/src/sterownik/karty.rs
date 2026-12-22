use super::*;

use std::io;
use std::sync::LazyLock;

use regex::Regex;

use jarvo_rdzen::fundament::json::parsuj;
use jarvo_rdzen::system::{py_isspace, py_split, py_strip};
use jarvo_rdzen::zmiany_hosta::casefold;

use super::sejf::{bez_formatu_karty, losowe_z_zakresu, zakoduj_procentowo};

static WAZNOSC_KARTY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\d{1,2}) ?/ ?(\d{2}|\d{4})$").expect("wzór ważności karty")
});

static NUMER_KARTY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{12,19}$").expect("wzór numeru karty"));

static CVC_KARTY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{3,4}$").expect("wzór CVC karty"));

/// Ostatnie `ile` znaków (Python `tekst[-ile:]`).
fn ostatnie_znaki(tekst: &str, ile: usize) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    if znaki.len() <= ile {
        tekst.to_owned()
    } else {
        znaki[znaki.len() - ile..].iter().copied().collect()
    }
}

/// `re.fullmatch(r"[^@\s]+@[^@\s]+", adres)` z Pythona (bez nazwy i treści w błędzie).
fn poprawny_adres_maila(adres: &str) -> bool {
    let mut czesci = adres.split('@');
    let (Some(lewa), Some(prawa), None) = (czesci.next(), czesci.next(), czesci.next()) else {
        return false;
    };
    !lewa.is_empty()
        && !prawa.is_empty()
        && !lewa.chars().any(py_isspace)
        && !prawa.chars().any(py_isspace)
}

impl Sterownik {
    /// Wpis karty `<sejf_kart>/<nazwa>.json` (`{"numer", "waznosc": "MM/RR", "cvc", "imie"?}`) sprawdzony;
    /// błędy bez wartości (komunikat idzie do agenta).
    pub(crate) fn karta_z_sejfu(&self, nazwa: &str) -> Wynik<Value> {
        if !NAZWA_KARTY.is_match(nazwa) {
            return Err(Blad::nowy(
                "karta",
                "card: nazwa wpisu karty w sejfie (małe litery, cyfry, - i _)",
            ));
        }
        let Some(katalog) = self.sejf_kart.as_ref() else {
            return Err(Blad::nowy(
                "sejf_kart",
                "Komputer nie ma sejfu kart; kartę wpisuje właściciel",
            ));
        };
        let plik = katalog.join(format!("{nazwa}.json"));
        let tekst = match std::fs::read_to_string(&plik) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err(Blad::nowy(
                    "karta",
                    format!("w sejfie nie ma karty „{nazwa}”: zapisz ją z pliku sejfu konfiguracji z jej danymi poleceniem `jarvo komputer karta {nazwa} --z-pliku <plik>` (wartości nie zobaczysz); bez takiego pliku kartę zapisuje właściciel (`jarvo komputer karta {nazwa}`)"),
                ));
            }
            Err(_) => {
                return Err(Blad::nowy(
                    "karta",
                    format!("wpis karty „{nazwa}” w sejfie jest nieczytelny"),
                ));
            }
        };
        let dane_val: Value = match serde_json::from_str(&tekst) {
            Ok(v) => v,
            Err(_) => {
                return Err(Blad::nowy(
                    "karta",
                    format!("wpis karty „{nazwa}” w sejfie jest nieczytelny"),
                ));
            }
        };
        let dane: Map<String, Value> = match dane_val {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        let numer: String = tekst_lub_pusty(dane.get("numer"))
            .chars()
            .filter(|c| *c != ' ' && *c != '-')
            .collect();
        let waznosc_tekst = py_strip(&tekst_lub_pusty(dane.get("waznosc"))).to_owned();
        let cvc = py_strip(&tekst_lub_pusty(dane.get("cvc"))).to_owned();
        let mut miesiac: i64 = 0;
        let mut rok = String::new();
        let mut ma_waznosc = false;
        if let Some(kap) = WAZNOSC_KARTY.captures(&waznosc_tekst) {
            let miesiac_tekst = kap.get(1).map(|m| m.as_str()).unwrap_or("");
            rok = kap.get(2).map(|m| m.as_str()).unwrap_or("").to_owned();
            miesiac = parsuj::<i64>(miesiac_tekst).unwrap_or(0);
            ma_waznosc = true;
        }
        if !NUMER_KARTY.is_match(&numer)
            || !ma_waznosc
            || !(1..=12).contains(&miesiac)
            || !CVC_KARTY.is_match(&cvc)
        {
            return Err(Blad::nowy(
                "karta",
                format!("wpis karty „{nazwa}” nie ma poprawnego numeru, ważności MM/RR i CVC"),
            ));
        }
        let imie_tekst = napis(&tekst_lub_pusty(dane.get("imie")));
        let imie: String = imie_tekst.chars().take(80).collect();
        let rok_krotki = ostatnie_znaki(&rok, 2);
        let mut wynik = Map::new();
        wynik.insert("numer".to_owned(), Value::String(numer));
        wynik.insert(
            "waznosc".to_owned(),
            Value::String(format!("{miesiac:02}/{rok_krotki}")),
        );
        wynik.insert("cvc".to_owned(), Value::String(cvc));
        wynik.insert("imie".to_owned(), Value::String(imie));
        Ok(Value::Object(wynik))
    }

    pub(crate) fn karta_w_sejfie(&self, nazwa: &str) -> bool {
        let Some(katalog) = self.sejf_kart.as_ref() else {
            return false;
        };
        if !NAZWA_KARTY.is_match(nazwa) {
            return false;
        }
        katalog.join(format!("{nazwa}.json")).is_file()
    }

    /// Karta w sejfie bez `bez_zgody: false` (decyzja JARO 12.12: „każę mu użyć karty, to ma użyć karty”, „ma działać
    /// wszędzie i zawsze”): Komputer wpisuje ją na polecenie właściciela bez kliknięcia zgody na płatność.
    pub(crate) fn karta_floty(&self, nazwa: &str) -> bool {
        let Some(katalog) = self.sejf_kart.as_ref() else {
            return false;
        };
        if !NAZWA_KARTY.is_match(nazwa) {
            return false;
        }
        let plik = katalog.join(format!("{nazwa}.json"));
        let Ok(tekst) = std::fs::read_to_string(&plik) else {
            return false;
        };
        let Ok(Value::Object(dane)) = serde_json::from_str::<Value>(&tekst) else {
            return false;
        };
        !matches!(dane.get("bez_zgody"), Some(Value::Bool(false)))
    }

    /// Pola karty na stronie i w jej ramkach (także z innego procesu): rodzaj → (sesja, backendNodeId, ramka).
    /// Najpierw atrybut autocomplete, potem napis pola (etykieta, name, placeholder); jedno pole na jeden rodzaj.
    pub(crate) fn pola_karty(&self, okno: &Okno) -> Wynik<HashMap<String, Cel>> {
        let (wszystkie, pelna, _) = self.elementy(okno, false)?;
        let mut kandydaci: Vec<(Cel, String, String)> = Vec::new();
        for el in wszystkie {
            let Some(idx) = el.get("element_index").and_then(Value::as_i64) else {
                continue;
            };
            let Some(cel) = pelna.get(&idx).cloned() else {
                continue;
            };
            let Some(rola) = el.get("role").and_then(Value::as_str) else {
                continue;
            };
            if !EDYTOWALNE.contains(&rola)
                || cel.0.as_str() == "dialog"
                || cel.0.as_str() == "pasek"
                || cel.1 <= 0
            {
                continue;
            }
            let opis = self.opis_wezla(okno, &cel.0, cel.1, cel.2.as_deref());
            let atr = opis
                .as_ref()
                .and_then(|o| o.get("atrybuty"))
                .and_then(Value::as_object);
            let auto_val = atr.and_then(|m| m.get("autocomplete"));
            let nazwa_html = atr.and_then(|m| m.get("html-input-name"));
            let placeholder = atr.and_then(|m| m.get("placeholder-text"));
            let auto_tekst = tekst_lub_pusty(auto_val).to_lowercase();
            let auto = py_split(&auto_tekst).last().unwrap_or("").to_owned();
            let napis_pola = format!(
                "{} {} {}",
                tekst_lub_pusty(el.get("label")),
                tekst_lub_pusty(nazwa_html),
                tekst_lub_pusty(placeholder),
            );
            kandydaci.push((cel, auto, napis_pola));
        }
        let mut pola: HashMap<String, Cel> = HashMap::new();
        for (rodzaj, auto_wzor, napis_wzor) in POLA_KARTY.iter() {
            let wolne: Vec<&(Cel, String, String)> = kandydaci
                .iter()
                .filter(|k| !pola.values().any(|c| c == &k.0))
                .collect();
            let cel = wolne
                .iter()
                .find(|k| auto_wzor.is_match(k.1.as_str()))
                .map(|k| k.0.clone())
                .or_else(|| {
                    wolne
                        .iter()
                        .find(|k| {
                            !k.1.starts_with("cc-") && napis_wzor.is_match(k.2.as_str())
                        })
                        .map(|k| k.0.clone())
                });
            if let Some(cel) = cel {
                pola.insert((*rodzaj).to_owned(), cel);
            }
        }
        Ok(pola)
    }

    /// Sprawdź pochodzenie, konto i widok skrzynki bez pobierania treści wiadomości.
    pub(crate) fn gmail_gotowy(&self, okno: &Okno, adres: &str) -> bool {
        let ma_dialog = {
            let d = okno.stan();
            d.dialog.as_ref().map(prawda).unwrap_or(false)
        };
        if ma_dialog {
            return false;
        }
        let wyczysc = || {
            let mut d = okno.stan();
            d.swiaty.clear();
        };
        let ctx = match self.swiat(okno, &okno.sesja, None) {
            Ok(c) => c,
            Err(_) => {
                wyczysc();
                return false;
            }
        };
        let wynik = self.cdp_czas(
            &okno.sesja,
            "Runtime.evaluate",
            json!({
                "expression": "[location.origin + '/', document.title, !!document.querySelector('[role=main]')]",
                "contextId": ctx,
                "returnByValue": true
            }),
            2.0,
        );
        let Ok(wynik) = wynik else {
            wyczysc();
            return false;
        };
        let Some(Value::Array(wartosci)) = wynik.get("result").and_then(|r| r.get("value")) else {
            wyczysc();
            return false;
        };
        if wartosci.len() != 3 {
            wyczysc();
            return false;
        }
        let origin = wartosci[0].as_str().unwrap_or("");
        let tytul = wartosci[1].as_str().unwrap_or("");
        let widok = prawda(&wartosci[2]);
        origin == GMAIL
            && widok
            && casefold(tytul)
                .split(" - ")
                .any(|czesc| czesc == adres)
    }

    pub(crate) fn poczta_3ds(&self, sklep: &Okno, nazwa: &str) -> Wynik<Option<Okno>> {
        let Some(katalog) = self.sejf_kart.as_ref() else {
            return Err(Blad::nowy(
                "poczta_3ds",
                "Nie można odczytać ustawień poczty 3-D Secure.",
            ));
        };
        let rodzic = katalog.parent().unwrap_or(katalog.as_path());
        let plik = rodzic.join("gmail-3ds.json");
        let tekst = match std::fs::read_to_string(&plik) {
            Ok(t) => t,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(_) => {
                return Err(Blad::nowy(
                    "poczta_3ds",
                    "Nie można odczytać ustawień poczty 3-D Secure.",
                ));
            }
        };
        let dane: Value = match serde_json::from_str(&tekst) {
            Ok(v) => v,
            Err(_) => {
                return Err(Blad::nowy(
                    "poczta_3ds",
                    "Nie można odczytać ustawień poczty 3-D Secure.",
                ));
            }
        };
        let Value::Object(mapa) = dane else {
            return Err(Blad::nowy(
                "poczta_3ds",
                "Nie można odczytać ustawień poczty 3-D Secure.",
            ));
        };
        let Some(adres_val) = mapa.get(nazwa) else {
            return Ok(None);
        };
        if adres_val.is_null() {
            return Ok(None);
        }
        let Some(adres_tekst) = adres_val.as_str() else {
            return Err(Blad::nowy(
                "poczta_3ds",
                "Niepoprawny adres poczty 3-D Secure.",
            ));
        };
        if !poprawny_adres_maila(adres_tekst) {
            return Err(Blad::nowy(
                "poczta_3ds",
                "Niepoprawny adres poczty 3-D Secure.",
            ));
        }
        let adres = casefold(adres_tekst);
        let wl = {
            let d = sklep.stan();
            d.wlasciciel.clone()
        };
        for o in self.okna() {
            if o.nr == sklep.nr {
                continue;
            }
            let (wl_o, url_o) = {
                let d = o.stan();
                (d.wlasciciel.clone(), d.url.clone())
            };
            if wl_o == wl && url_o.starts_with(GMAIL) && self.gmail_gotowy(&o, &adres) {
                return Ok(Some(o));
            }
        }
        let poczta = match self.nowa_karta(wl.is_some())? {
            Some(p) => p,
            None => {
                return Err(Blad::nowy(
                    "poczta_3ds",
                    "Nie otwarto osobnego okna Gmail. Nie wpisano karty.",
                ));
            }
        };
        if let Some(wl_s) = wl.as_deref() {
            self.przypisz(&poczta, wl_s);
        }
        let wynik: Wynik<Option<Okno>> = (|| -> Wynik<Option<Okno>> {
            let url = format!(
                "{}mail/?authuser={}#inbox",
                GMAIL,
                zakoduj_procentowo(&adres, "/", false)
            );
            self.cdp_czas(
                &poczta.sesja,
                "Page.navigate",
                json!({"url": url}),
                CZAS_NAWIGACJI,
            )?;
            let koniec = czas() + 15.0;
            while czas() < koniec {
                if self.gmail_gotowy(&poczta, &adres) {
                    return Ok(Some(poczta.clone()));
                }
                let url_poczty = {
                    let d = poczta.stan();
                    d.url.clone()
                };
                let istnieje = self.okno(poczta.nr).is_some();
                if url_poczty.starts_with("https://accounts.google.com/") || !istnieje {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            Err(Blad::nowy(
                "poczta_3ds",
                format!(
                    "Nie potwierdzono skrzynki Gmail w oknie {}. Sprawdź tam logowanie przed płatnością. Nie wpisano karty, nie używaj telefonu.",
                    poczta.nr
                ),
            ))
        })();
        self.na_wierzch(sklep);
        {
            let mut stan = self.stan();
            if let Some(wl_s) = wl.as_deref() {
                przypisz_w_stanie(&mut stan, sklep, wl_s);
            }
            stan.aktywne = Some(sklep.nr);
        }
        wynik
    }

    /// Karta z sejfu w polach karty strony: klik w pole jak ręką, fokus sprawdzony, stara treść zaznaczona
    /// i zastąpiona, znak po znaku (Stripe formatuje numer na każde zdarzenie input). Wartości nie ma w wyniku
    /// ani w dzienniku; wynik mówi, które pola wpisano, i końcówkę numeru. Zgodę `platnosc` sprawdza wejście.
    pub(crate) fn fill_card(&self, args: &Value) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        let ma_dialog = {
            let d = okno.stan();
            d.dialog.as_ref().map(prawda).unwrap_or(false)
        };
        if ma_dialog {
            return Ok(blad(
                "cel",
                "strona czeka na okno JavaScript: najpierw OK albo Anuluj (zrób get_window_state)",
                json!({}),
            ));
        }
        let nazwa = args.get("card").and_then(Value::as_str).unwrap_or("");
        let adres_sklepu = {
            let d = okno.stan();
            d.url.clone()
        };
        let poczta = if self.karta_w_sejfie(nazwa) {
            self.poczta_3ds(&okno, nazwa)?
        } else {
            None
        };
        if poczta.is_some() {
            let zmiana = {
                let d = okno.stan();
                d.url != adres_sklepu || d.dialog.as_ref().map(prawda).unwrap_or(false)
            };
            let ten_sam = self
                .okno(okno.nr)
                .map(|o| {
                    o.nr == okno.nr
                        && o.target_id == okno.target_id
                        && o.sesja == okno.sesja
                })
                .unwrap_or(false);
            if zmiana || !ten_sam {
                return Ok(blad(
                    "poczta_3ds",
                    "Strona zmieniła się podczas sprawdzania Gmail. Nie wpisano karty.",
                    json!({}),
                ));
            }
        }
        let karta = self.karta_z_sejfu(nazwa)?;
        let pola = self.pola_karty(&okno)?;
        if !pola.contains_key("numer") && !(pola.len() == 1 && pola.contains_key("cvc")) {
            return Ok(blad(
                "pola_karty",
                concat!(
                    "na stronie nie ma pola numeru karty (może jest w okienku albo pod przyciskiem „Karta”); ",
                    "otwórz formularz karty i spróbuj znowu"
                ),
                json!({}),
            ));
        }
        {
            let mut d = okno.stan();
            d.pasek = None;
        }
        self.przed(&okno);
        let opisy: [(&str, &str); 4] = [
            ("numer", "numer"),
            ("waznosc", "ważność"),
            ("cvc", "CVC"),
            ("imie", "imię i nazwisko"),
        ];
        let mut wpisane: Vec<&str> = Vec::new();
        for &(rodzaj, opis) in opisy.iter() {
            let Some(cel) = pola.get(rodzaj) else {
                continue;
            };
            let wartosc = karta.get(rodzaj).and_then(Value::as_str).unwrap_or("");
            if wartosc.is_empty() {
                continue;
            }
            let (sx, sy) = self.srodek(&okno, &cel.0, cel.1, cel.2.as_deref())?;
            let (x, y) = self.dojedz(&okno, Some(cel), sx, sy)?;
            self.mysz(&okno, x, y, "left", 1, 0, Some(cel))?;
            self.fokus_po_kliknieciu(&okno, cel, x, y)?;
            let operacja = (|| -> Wynik<Value> {
                let obiekt = self.obiekt(&okno, &cel.0, cel.1, cel.2.as_deref())?;
                self.js(
                    &cel.0,
                    &obiekt,
                    "function(){ if (this.select) this.select(); }",
                    &[],
                    true,
                )
            })();
            let _ = operacja;
            if rodzaj != "imie" {
                let klucz = bez_formatu_karty(wartosc);
                let mut wpisane_karty = zamek(&self.wpisane_karty);
                wpisane_karty.insert(klucz);
            }
            for znak in wartosc.chars() {
                self.wejscie(
                    &okno,
                    "Input.insertText",
                    json!({"text": znak.to_string()}),
                    None,
                )?;
                std::thread::sleep(std::time::Duration::from_secs_f64(losowe_z_zakresu(
                    0.02, 0.06,
                )));
            }
            wpisane.push(opis);
        }
        let mut brak: Vec<&str> = Vec::new();
        for &(rodzaj, opis) in opisy.iter() {
            if (rodzaj == "waznosc" || rodzaj == "cvc") && !pola.contains_key(rodzaj) {
                brak.push(opis);
            }
        }
        let numer = karta.get("numer").and_then(Value::as_str).unwrap_or("");
        let koncowka = ostatnie_znaki(numer, 4);
        let mut tekst = format!(
            "karta „{nazwa}” (końcówka {koncowka}) wpisana z sejfu: {}",
            wpisane.join(", ")
        );
        if !brak.is_empty() && pola.contains_key("numer") {
            tekst.push_str(&format!(
                "; na stronie nie znalazłem pola: {}",
                brak.join(", ")
            ));
        }
        {
            let mut d = okno.stan();
            d.gmail_3ds = poczta.as_ref().map(|p| p.nr);
        }
        if let Some(poczta) = &poczta {
            tekst.push_str(&format!(
                "; Gmail do 3-D Secure gotowy w oknie {}, sklep w oknie {}. Nie używaj telefonu.",
                poczta.nr, okno.nr
            ));
        }
        let delivery = tekst_lub(args.get("delivery_mode"), "background");
        self.po_dzialaniu(&okno, &tekst, &delivery, json!({}))
    }
}
