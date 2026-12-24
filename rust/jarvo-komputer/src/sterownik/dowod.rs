//! Dowód skutku działania: treść i stan elementu odczytane ze strony po działaniu oraz położenie elementów, których
//! sam napis nie wyróżnia (bez nazwy albo kilka takich samych).

use super::migawka::SurowyElement;
use super::*;

/// Najdłuższy napis sąsiada w opisie położenia.
const MAKS_SASIAD: usize = 80;

/// Element strony odczytany w jednej chwili.
pub(crate) struct Pole {
    pub(crate) wartosc: Option<String>,
    /// Hasło, karta albo kod: treść porównujemy, ale nie pokazujemy.
    tajne: bool,
    /// (co, włączone): stan pola wyboru, przełącznika, karty albo rozwijanej sekcji.
    stan: Option<(String, bool)>,
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
enum Zgodnosc {
    Ta,
    InnyZapis,
    ZReszta,
    Inna,
}

fn litery(tekst: &str) -> String {
    tekst
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn liczby(tekst: &str) -> Vec<&str> {
    tekst
        .split(|c: char| !c.is_ascii_digit())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Porównanie wpisu z treścią pola; strona może zmienić zapis (spacje, wielkość liter, myślniki, numer kierunkowy,
/// data od roku), a to dalej ta sama treść.
fn zgodnosc(chciane: &str, jest: &str) -> Zgodnosc {
    let (a, b) = (napis(chciane), napis(jest));
    if a == b {
        return Zgodnosc::Ta;
    }
    let (la, lb) = (litery(&a), litery(&b));
    if !la.is_empty() && la == lb {
        return Zgodnosc::InnyZapis;
    }
    let same_cyfry = |t: &str| !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit());
    if same_cyfry(&la) && same_cyfry(&lb) {
        let numer = la.len() >= 7 && lb.len() <= la.len() + 4 && lb.ends_with(&la);
        let (mut da, db) = (liczby(&a), liczby(&b));
        da.reverse();
        let data = da.len() == 3 && da == db && (da[0].len() == 4 || da[2].len() == 4);
        if numer || data {
            return Zgodnosc::InnyZapis;
        }
    }
    if !a.is_empty() && b.contains(&a) {
        return Zgodnosc::ZReszta;
    }
    Zgodnosc::Inna
}

fn nazwa_stanu(co: &str, wlaczony: bool) -> &'static str {
    match (co, wlaczony) {
        ("pressed", true) => "wciśnięte",
        ("pressed", false) => "niewciśnięte",
        ("selected", true) => "wybrane",
        ("selected", false) => "niewybrane",
        ("expanded", true) => "rozwinięte",
        ("expanded", false) => "zwinięte",
        (_, true) => "zaznaczone",
        (_, false) => "niezaznaczone",
    }
}

/// Dowód działania bez własnego odczytu elementu: z porównania strony sprzed działania i po nim (`effect` paragonu).
pub(crate) fn dowod_strony(efekt: Option<&Value>) -> Value {
    match efekt.and_then(Value::as_str) {
        Some("confirmed") => json!({"confirmed": true, "text": "strona się zmieniła"}),
        Some("suspected_noop") => json!({"confirmed": false, "text": "nic się nie zmieniło"}),
        _ => json!({"confirmed": null, "text": "skutku nie da się sprawdzić"}),
    }
}

/// Komunikat kroku z oceną: co jest potwierdzone, a co nie i dlaczego.
pub(crate) fn z_werdyktem(komunikat: &str, dowod: &Value) -> String {
    let ocena = match dowod.get("confirmed").and_then(Value::as_bool) {
        Some(true) => return format!("{komunikat} → potwierdzone"),
        Some(false) => "NIEPOTWIERDZONE",
        None => "bez dowodu",
    };
    let powod = tekst_lub_pusty(dowod.get("text"));
    if komunikat.contains(&powod) {
        format!("{komunikat} → {ocena}")
    } else {
        format!("{komunikat} → {ocena}: {powod}")
    }
}

impl Sterownik {
    pub(crate) fn odczyt_pola(&self, okno: &Okno, cel: &Cel) -> Option<Pole> {
        let obiekt = self.obiekt(okno, &cel.0, cel.1, cel.2.as_deref()).ok()?;
        let w = self.js(&cel.0, &obiekt, JS_POLE, &[], true).ok()?;
        w.is_object().then(|| Pole {
            wartosc: w.get("wartosc").and_then(Value::as_str).map(str::to_owned),
            tajne: w.get("tajne").is_some_and(prawda),
            stan: w
                .get("co")
                .and_then(Value::as_str)
                .zip(w.get("stan").and_then(Value::as_bool))
                .map(|(co, stan)| (co.to_owned(), stan)),
        })
    }

    /// Dowód wpisu: czy pole ma wpisaną treść. `dopisek`: tekst dopisany do tego, co już było, też się liczy
    /// (`exact` mówi, czy pole ma tylko wpisany tekst).
    pub(crate) fn dowod_wpisu(&self, pole: Option<&Pole>, chciane: &str, dopisek: bool) -> Option<Value> {
        let pole = pole?;
        let jest = pole.wartosc.as_deref()?;
        let zgodne = zgodnosc(chciane, jest);
        let tresc = self.bez_karty(jest);
        let widac = !pole.tajne && tresc == jest;
        let pokazane = if napis(jest).is_empty() {
            "jest puste".to_owned()
        } else if widac {
            format!("ma „{}”", przyciety(&napis(&tresc), 200))
        } else {
            "ma inną treść".to_owned()
        };
        let (potwierdzone, tekst) = match zgodne {
            Zgodnosc::Ta => (true, "pole ma wpisaną treść".to_owned()),
            Zgodnosc::InnyZapis if widac => (true, format!("pole ma wpisaną treść w zapisie strony: „{tresc}”")),
            Zgodnosc::InnyZapis => (true, "pole ma wpisaną treść w zapisie strony".to_owned()),
            Zgodnosc::ZReszta if dopisek && widac => (true, format!("pole {pokazane}, razem z wcześniejszą treścią")),
            Zgodnosc::ZReszta if dopisek => (true, "pole ma też wcześniejszą treść".to_owned()),
            _ => (false, format!("pole {pokazane}, a nie to, co miało być wpisane")),
        };
        let cale = matches!(zgodne, Zgodnosc::Ta | Zgodnosc::InnyZapis);
        Some(json!({"confirmed": potwierdzone, "text": tekst, "exact": cale}))
    }

    /// Element ze stanem (pole wyboru, przełącznik, karta): tylko taki ma dowód stanu po kliknięciu.
    pub(crate) fn stan_do_dowodu(&self, okno: &Okno, cel: Option<&Cel>) -> Option<(String, bool)> {
        self.odczyt_pola(okno, cel?)?.stan
    }

    /// Dowód kliknięcia elementu ze stanem. Pole wyboru, które nie zmieniło stanu, to działanie bez skutku; opcja,
    /// karta i sekcja mogły stać tak od początku, więc wtedy decyduje zmiana strony (`None`).
    pub(crate) fn dowod_stanu(&self, okno: &Okno, cel: Option<&Cel>, przed: Option<(String, bool)>) -> Option<Value> {
        let (co, stary) = przed?;
        let (nowe_co, nowy) = self.stan_do_dowodu(okno, cel)?;
        if co != nowe_co {
            return None;
        }
        let tekst = nazwa_stanu(&co, nowy);
        if stary != nowy {
            return Some(
                json!({"confirmed": true, "text": format!("stan: {tekst}, przedtem {}", nazwa_stanu(&co, stary)), "state": nowy}),
            );
        }
        match co.as_str() {
            "radio" if nowy => {
                Some(json!({"confirmed": true, "text": format!("stan: {tekst}, tak jak przedtem"), "state": nowy}))
            }
            "checked" => {
                Some(json!({"confirmed": false, "text": format!("stan się nie zmienił: {tekst}"), "state": nowy}))
            }
            _ => None,
        }
    }

    /// Dokłada dowód do wyniku działania. Odczyt elementu wygrywa z porównaniem stron: zmiana gdzie indziej na stronie
    /// nie potwierdza wpisu, a pole z wpisaną treścią potwierdza go bez innej zmiany.
    pub(crate) fn z_dowodem(&self, mut wynik: Value, opis: &str, dowod: Option<Value>) -> Value {
        let Some(dowod) = dowod.filter(|_| !wynik.get("isError").is_some_and(prawda)) else {
            return wynik;
        };
        let potwierdzone = dowod.get("confirmed").and_then(Value::as_bool) == Some(true);
        let tekst = tekst_lub_pusty(dowod.get("text"));
        let Some(sc) = wynik.get_mut("structuredContent").and_then(Value::as_object_mut) else {
            return wynik;
        };
        let zmiana = sc.get("effect").and_then(Value::as_str) == Some("confirmed");
        let poczatek = if zmiana {
            tekst_lub_pusty(sc.get("message"))
        } else {
            self.bez_hasla(opis)
        };
        let wiadomosc = self.bez_hasla(&format!("{poczatek}; {tekst}"));
        let efekt = if potwierdzone { "confirmed" } else { "suspected_noop" };
        sc.insert("effect".to_owned(), json!(efekt));
        sc.insert("message".to_owned(), json!(wiadomosc));
        sc.insert("proof".to_owned(), dowod);
        if let Some(pierwszy) = wynik
            .get_mut("content")
            .and_then(Value::as_array_mut)
            .and_then(|c| c.first_mut())
            .and_then(Value::as_object_mut)
        {
            pierwszy.insert("text".to_owned(), json!(wiadomosc));
        }
        wynik
    }
}

fn pole_tekst<'a>(s: &'a SurowyElement, klucz: &str) -> &'a str {
    s.el.get(klucz).and_then(Value::as_str).unwrap_or("")
}

fn glebokosc(s: &SurowyElement) -> i64 {
    s.el.get("depth").and_then(Value::as_i64).unwrap_or(0)
}

/// Wiersz tabeli albo pozycja listy, w której leży element: jej tekst bez napisu samego elementu.
fn wiersz(surowe: &[SurowyElement], i: usize) -> Option<String> {
    let wlasny = pole_tekst(&surowe[i], "label");
    let mut rodzic = surowe[i].rodzic;
    for _ in 0..6 {
        let r = rodzic?;
        if matches!(pole_tekst(&surowe[r], "role"), "table row" | "list item") {
            let etykieta = pole_tekst(&surowe[r], "label");
            let tekst = if !etykieta.is_empty() && etykieta != wlasny {
                etykieta.to_owned()
            } else {
                let mut czesci: Vec<&str> = Vec::new();
                for s in surowe[r + 1..]
                    .iter()
                    .take_while(|s| glebokosc(s) > glebokosc(&surowe[r]))
                {
                    let t = pole_tekst(s, "label");
                    if !t.is_empty() && t != wlasny && !czesci.contains(&t) {
                        czesci.push(t);
                    }
                }
                czesci.join(" ")
            };
            return (!tekst.is_empty()).then(|| format!("w wierszu „{}”", przyciety(&tekst, MAKS_SASIAD)));
        }
        rodzic = surowe[r].rodzic;
    }
    None
}

/// Najbliższy napis na stronie i strona, po której od niego leży element.
fn sasiad(surowe: &[SurowyElement], i: usize) -> Option<String> {
    let (x, y, w, h) = surowe[i].prost?;
    let wlasny = pole_tekst(&surowe[i], "label");
    let mut naj: Option<(f64, &'static str, &str)> = None;
    for s in surowe {
        let t = pole_tekst(s, "label");
        let Some((sx, sy, sw, sh)) = s.prost else {
            continue;
        };
        let zawiera = sx <= x && sy <= y && sx + sw >= x + w && sy + sh >= y + h;
        if t.is_empty() || t == wlasny || zawiera || sw < 1.0 || sh < 1.0 {
            continue;
        }
        let wspolne = (y + h).min(sy + sh) - y.max(sy);
        let (odleglosc, gdzie) = if wspolne >= h.min(sh) * 0.5 {
            if sx + sw <= x + w / 2.0 {
                ((x - sx - sw).max(0.0), "na prawo od")
            } else {
                ((sx - x - w).max(0.0), "na lewo od")
            }
        } else {
            let bok = (sx - x - w).max(x - sx - sw).max(0.0);
            if sy + sh <= y + h / 2.0 {
                ((y - sy - sh).max(0.0) * 2.0 + bok, "pod")
            } else {
                ((sy - y - h).max(0.0) * 2.0 + bok, "nad")
            }
        };
        if naj.is_none_or(|(o, _, _)| odleglosc < o) {
            naj = Some((odleglosc, gdzie, t));
        }
    }
    naj.map(|(_, gdzie, t)| format!("{gdzie} „{}”", przyciety(t, MAKS_SASIAD)))
}

fn miejsce(prost: Option<(f64, f64, f64, f64)>, sz: f64, wy: f64) -> Option<String> {
    let (x, y, w, h) = prost?;
    let (sx, sy) = (x + w / 2.0, y + h / 2.0);
    if !(0.0..=sz).contains(&sx) || !(0.0..=wy).contains(&sy) {
        return Some("poza widokiem".to_owned());
    }
    let pion = if sy < wy / 3.0 {
        "u góry"
    } else if sy > wy * 2.0 / 3.0 {
        "u dołu"
    } else {
        "w połowie wysokości"
    };
    let poziom = if sx < sz / 3.0 {
        "po lewej"
    } else if sx > sz * 2.0 / 3.0 {
        "po prawej"
    } else {
        "na środku"
    };
    Some(format!("{pion} {poziom}"))
}

/// Nagłówek nad każdym z takich samych elementów, gdy każdy ma inny (karty): sąsiedni napis bywa w kartach ten sam.
fn czesci_strony(surowe: &[SurowyElement]) -> HashMap<usize, String> {
    let mut naglowek = "";
    let mut grupy: HashMap<(&str, &str), Vec<(usize, &str)>> = HashMap::new();
    for (i, s) in surowe.iter().enumerate() {
        let (rola, etykieta) = (pole_tekst(s, "role"), pole_tekst(s, "label"));
        if rola == "heading" {
            naglowek = etykieta;
        } else if !etykieta.is_empty() {
            grupy.entry((rola, etykieta)).or_default().push((i, naglowek));
        }
    }
    let rozne = |g: &Vec<(usize, &str)>| {
        let mut n: Vec<&str> = g.iter().map(|(_, n)| *n).filter(|n| !n.is_empty()).collect();
        n.sort_unstable();
        n.dedup();
        n.len() == g.len()
    };
    let opis = |(i, n): (usize, &str)| (i, format!("w części „{}”", przyciety(n, MAKS_SASIAD)));
    grupy.into_values().filter(rozne).flatten().map(opis).collect()
}

/// `near` elementów, na które wolno kliknąć, a których napis nie wskazuje: bez nazwy (z miejscem w oknie) i takich samych
/// po kilka na stronie.
pub(crate) fn opisz_polozenie(surowe: &mut [SurowyElement], sz: f64, wy: f64) {
    const ROLE_Z_OPISEM: &[&str] = &[
        "push button",
        "toggle button",
        "link",
        "check box",
        "radio button",
        "entry",
        "spin button",
        "combo box",
        "menu item",
    ];
    let mut ile: HashMap<(&str, &str), usize> = HashMap::new();
    for s in surowe.iter() {
        *ile.entry((pole_tekst(s, "role"), pole_tekst(s, "label"))).or_insert(0) += 1;
    }
    let czesci_strony = czesci_strony(surowe);
    let opisy: Vec<(usize, String)> = surowe
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let (rola, etykieta) = (pole_tekst(s, "role"), pole_tekst(s, "label"));
            if !ROLE_Z_OPISEM.contains(&rola) || !(etykieta.is_empty() || ile[&(rola, etykieta)] > 1) {
                return None;
            }
            let mut czesci: Vec<String> = wiersz(surowe, i)
                .or_else(|| czesci_strony.get(&i).cloned())
                .or_else(|| sasiad(surowe, i))
                .into_iter()
                .collect();
            if etykieta.is_empty() {
                czesci.extend(miejsce(s.prost, sz, wy));
            }
            (!czesci.is_empty()).then(|| (i, czesci.join(", ")))
        })
        .collect();
    for (i, opis) in opisy {
        if let Some(obj) = surowe[i].el.as_object_mut() {
            obj.insert("near".to_owned(), Value::String(opis));
        }
    }
}

/// Element w wierszu wyniku: rola i napis, a bez napisu położenie, nigdy zgadnięta nazwa.
pub(crate) fn opis_elementu_celu(el: &Value) -> String {
    let rola = tekst_lub_pusty(el.get("role"));
    let etykieta = tekst_lub_pusty(el.get("label"));
    let obok = tekst_lub_pusty(el.get("near"));
    let nazwa = if etykieta.is_empty() {
        " bez nazwy".to_owned()
    } else {
        format!(" „{}”", przyciety(&etykieta, 60))
    };
    let gdzie = if obok.is_empty() {
        String::new()
    } else {
        format!(" ({obok})")
    };
    format!("{rola}{nazwa}{gdzie}")
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn ta_sama_tresc_w_innym_zapisie_i_inna_tresc() {
        for (chciane, jest, wynik) in [
            ("Anna  Testowa", "Anna Testowa", Zgodnosc::Ta),
            ("600 100 201", "+48 600-100-201", Zgodnosc::InnyZapis),
            ("20.01.2027", "2027-01-20", Zgodnosc::InnyZapis),
            ("jan@x.pl", "JAN@X.PL", Zgodnosc::InnyZapis),
            ("telefon", "stary telefon", Zgodnosc::ZReszta),
            ("60", "160", Zgodnosc::ZReszta),
            ("2027-01-20", "2027-01-19", Zgodnosc::Inna),
            ("01.02.2027", "02.01.2027", Zgodnosc::Inna),
            ("00-001 Warszawa", "00-0", Zgodnosc::Inna),
            ("Paczkomat", "", Zgodnosc::Inna),
        ] {
            assert_eq!(zgodnosc(chciane, jest), wynik, "{chciane} / {jest}");
        }
    }
}
