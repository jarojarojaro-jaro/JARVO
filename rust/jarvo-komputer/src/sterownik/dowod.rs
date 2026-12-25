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

/// Liczba z jednego zapisu: „1 250,00”, „1,250.00” i „1250” to ta sama część całkowita, a część dziesiętna jest
/// osobno (`None`: zapis jej nie ma). Data, godzina i numer z kropkami to nie liczba.
fn liczba(zapis: &str) -> Option<(String, Option<String>)> {
    // „.50” to pół, a w „cena, 5” przecinek należy do zdania
    let zapis = zapis.trim();
    let zapis = match zapis.strip_prefix(['.', ',']) {
        Some(dalej) if !dalej.starts_with(|c: char| c.is_ascii_digit()) => dalej,
        _ => zapis,
    };
    let zapis: String = zapis
        .chars()
        .filter(|c| !c.is_whitespace() && !matches!(c, '\'' | '’'))
        .collect();
    let zapis = zapis.trim_end_matches(['.', ',']);
    let tysiace = |t: &str, znak: char| {
        let mut grupy = t.split(znak);
        let pierwsza = grupy.next().unwrap_or("");
        (1..=3).contains(&pierwsza.len()) && !pierwsza.starts_with('0') && grupy.all(|g| g.len() == 3)
    };
    let same_cyfry = |t: &str| t.chars().filter(char::is_ascii_digit).collect::<String>();
    let bez_zer = |t: &str| same_cyfry(t).trim_start_matches('0').to_owned();
    let Some(i) = zapis.rfind(['.', ',']) else {
        return Some((bez_zer(zapis), None));
    };
    let (znak, inny) = if zapis[i..].starts_with('.') {
        ('.', ',')
    } else {
        (',', '.')
    };
    if !zapis.contains(inny) && tysiace(zapis, znak) {
        return Some((bez_zer(zapis), None));
    }
    let (calosc, ulamek) = (&zapis[..i], &zapis[i + 1..]);
    let z_grupami = calosc.contains(inny) && tysiace(calosc, inny);
    let data = calosc.len() > 1 && calosc.starts_with('0');
    if calosc.contains(znak) || data || (calosc.contains(inny) && !z_grupami) {
        return None;
    }
    Some((bez_zer(calosc), Some(ulamek.trim_end_matches('0').to_owned())))
}

/// Czy liczba, przed którą stoi `przed`, jest ujemna: „-50”, „-$50”, „-PLN 50”, „PLN -50”, „Kwota: -50”, „CHF-50.00”.
/// Myślnik w „10:00-12:00”, „AB-123” i „Rata - 50 zł” to nie minus.
fn ujemna(przed: &str, dziesietna: bool) -> bool {
    let Some((przed, waluta)) = przed.rsplit_once(['-', '−']) else {
        return false;
    };
    if waluta.contains(|c: char| c.is_ascii_digit()) || waluta.chars().filter(|c| c.is_alphabetic()).count() > 3 {
        return false;
    }
    match przed.chars().next_back() {
        None => true,
        Some(c) if c.is_alphabetic() => dziesietna && waluta.is_empty(),
        Some(c) => !c.is_numeric() && !waluta.starts_with(char::is_whitespace),
    }
}

/// Czy liczby z częścią dziesiętną są w obu tekstach te same: „1250” i „1 250,00 zł” tak, a „1250.00” i „125000” albo
/// „12,50” i „1250” nie, choć mają te same cyfry. Inny znak którejkolwiek liczby to inna kwota. `None`: nie ma czego
/// porównać.
fn te_same_kwoty(a: &str, b: &str) -> Option<bool> {
    let zapisy = |t: &str| -> Vec<(bool, Option<(String, Option<String>)>)> {
        let obcy = |c: char| !(c.is_ascii_digit() || c.is_whitespace() || matches!(c, '.' | ',' | '\'' | '’'));
        let mut koniec = 0;
        t.split_inclusive(obcy)
            .filter_map(|z| {
                let poczatek = koniec;
                koniec += z.len();
                let cyfra = poczatek + z.find(|c: char| c.is_ascii_digit())?;
                let liczba = liczba(z.trim_end_matches(obcy));
                let dziesietna = liczba.as_ref().is_some_and(|(_, ulamek)| ulamek.is_some());
                Some((ujemna(&t[..cyfra], dziesietna), liczba))
            })
            .collect()
    };
    let (a, b) = (zapisy(a), zapisy(b));
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    if a.iter().zip(&b).any(|((x, _), (y, _))| x != y) {
        return Some(false);
    }
    a.into_iter()
        .zip(b)
        .filter_map(|((_, x), (_, y))| x.zip(y))
        .filter(|(x, y)| x.1.is_some() || y.1.is_some())
        .map(|(x, y)| x.0 == y.0 && x.1.unwrap_or_default() == y.1.unwrap_or_default())
        .reduce(|wszystkie, ta| wszystkie && ta)
}

/// `wpis` stoi w `pole` osobno, a nie jako część dłuższej liczby („60” w „160”, „250.00” w „1,250.00”) ani po minusie.
fn stoi_osobno(wpis: &str, pole: &str) -> bool {
    let cyfra = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    let (od_cyfry, do_cyfry) = (cyfra(wpis.chars().next()), cyfra(wpis.chars().next_back()));
    let dziesietna = liczba(wpis).is_some_and(|(_, ulamek)| ulamek.is_some());
    pole.match_indices(wpis).any(|(i, _)| {
        let mut przed = pole[..i].chars().rev();
        let mut po = pole[i + wpis.len()..].chars();
        let (p, n) = (przed.next(), po.next());
        let ciag_przed = cyfra(p)
            || (p.is_some_and(|c| matches!(c, '.' | ',') || (dziesietna && c.is_whitespace())) && cyfra(przed.next()));
        let ciag_po = cyfra(n) || (matches!(n, Some('.' | ',')) && cyfra(po.next()));
        !(od_cyfry && (ciag_przed || ujemna(&pole[..i], dziesietna)) || do_cyfry && ciag_po)
    })
}

/// Porównanie wpisu z treścią pola; strona może zmienić zapis (spacje, wielkość liter, myślniki, numer kierunkowy,
/// data od roku), a to dalej ta sama treść. Inna kwota to zawsze inna treść.
fn zgodnosc(chciane: &str, jest: &str) -> Zgodnosc {
    let (a, b) = (napis(chciane), napis(jest));
    if a == b {
        return Zgodnosc::Ta;
    }
    let (la, lb) = (litery(&a), litery(&b));
    let kwoty = te_same_kwoty(&a, &b);
    // strona dopisuje grosze i walutę: „1250” to „1 250,00 zł”
    let sama_kwota = |t: &str, waluta: usize| t.chars().filter(|c| c.is_alphabetic()).count() <= waluta;
    if !la.is_empty() && la == lb && kwoty != Some(false)
        || kwoty == Some(true) && sama_kwota(&a, 0) && sama_kwota(&b, 3)
    {
        return Zgodnosc::InnyZapis;
    }
    let same_cyfry = |t: &str| !t.is_empty() && t.bytes().all(|c| c.is_ascii_digit());
    if same_cyfry(&la) && same_cyfry(&lb) && kwoty != Some(false) {
        // krótszy numer z cyframi z przodu to kierunkowy tylko z plusem albo zerami, inaczej to większa liczba
        let kierunkowy = la.len() >= 9 || b.starts_with(['+', '(']) || lb.starts_with("00");
        let numer = la.len() >= 7 && kierunkowy && lb.len() <= la.len() + 4 && lb.ends_with(&la);
        let (mut da, db) = (liczby(&a), liczby(&b));
        da.reverse();
        let data = da.len() == 3 && da == db && (da[0].len() == 4 || da[2].len() == 4);
        if numer || data {
            return Zgodnosc::InnyZapis;
        }
    }
    if !a.is_empty() && kwoty != Some(false) && stoi_osobno(&a, &b) {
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
            ("60", "Lipowa 60", Zgodnosc::ZReszta),
            ("60", "160", Zgodnosc::Inna),
            ("2027-01-20", "2027-01-19", Zgodnosc::Inna),
            ("01.02.2027", "02.01.2027", Zgodnosc::Inna),
            ("00-001 Warszawa", "00-0", Zgodnosc::Inna),
            ("Paczkomat", "", Zgodnosc::Inna),
        ] {
            assert_eq!(zgodnosc(chciane, jest), wynik, "{chciane} / {jest}");
        }
    }

    #[test]
    fn inna_kwota_nigdy_nie_jest_potwierdzona() {
        for (chciane, jest) in [
            ("1250.00", "125000"),
            ("1250.00", "1 250 00"),
            ("1250.00", "125 000 zł"),
            ("1250.00 zł", "125000 zł"),
            ("1250.00", "12.500,0"),
            ("1250.00", "1125000"),
            ("1 250,00", "125000"),
            ("1 250,00", "125 000"),
            ("1\u{a0}250,00", "125.000"),
            ("1,250.00", "125000"),
            ("1,250.00", "125,000"),
            ("12500.00", "112500.00"),
            ("12,50", "1250"),
            ("1250", "12,50"),
            ("0,50", "050"),
            (".50", "50"),
            ("-50.00", "50.00"),
            ("50.00", "-50.00"),
            ("50.00", "PLN -50.00"),
            ("50.00", "CHF-50.00"),
            ("50.00", "-PLN 50.00"),
            ("50.00", "€ −50,00"),
            ("50.00", "Kwota: -50.00"),
            ("50.00", "Rata 2: -50.00 zł"),
            ("50", "Saldo -50 zł"),
            ("-50.00", "Kwota: 50.00"),
            ("2500000", "12500000"),
        ] {
            assert_eq!(zgodnosc(chciane, jest), Zgodnosc::Inna, "{chciane} / {jest}");
        }
        let zapisy = ["1250.00", "1 250,00", "1,250.00", "1.250,00", "1'250.00"];
        for chciane in zapisy {
            for jest in zapisy.into_iter().filter(|j| *j != chciane) {
                assert_eq!(zgodnosc(chciane, jest), Zgodnosc::InnyZapis, "{chciane} / {jest}");
            }
        }
        for (chciane, jest) in [
            (".50", "0.50"),
            ("Cena, 5.00", "cena, 5,00"),
            ("1250", "1 250,00 zł"),
            ("1250", "1250.00"),
            ("1250.00", "1250"),
            ("12,5", "12.50 PLN"),
            ("1250", "1 250"),
            ("1250", "1,250"),
            ("12.30", "12:30"),
            ("01.02", "0102"),
            ("20.01.2027", "20012027"),
            ("22.123.45.67", "221234567"),
            ("600100201", "48600100201"),
            ("2222 3333", "+48 2222 3333"),
            ("-50.00", "-50,00 zł"),
            ("AB 123", "AB-123"),
            ("10:00 12:00", "10:00-12:00"),
        ] {
            assert_eq!(zgodnosc(chciane, jest), Zgodnosc::InnyZapis, "{chciane} / {jest}");
        }
    }

    #[test]
    fn wpis_dopisany_do_cyfr_w_polu_to_inna_liczba() {
        let st = Sterownik::nowy(
            Arc::new(jarvo_logika_komputera::komputer_cdp::Przegladarka::new()),
            std::env::temp_dir().join("jarvo-dowod-test"),
            true,
            None,
            None,
            None,
            None,
            None,
        );
        for (chciane, jest, potwierdzone) in [
            ("1250.00", "11250.00", false),
            ("1250.00", "1 1250.00", false),
            ("1 250,00", "31 250,00", false),
            ("1,250.00", "1,250.009", false),
            ("60", "160", false),
            ("250.00", "1,250.00", false),
            ("50.00", "-50.00", false),
            ("50.00", "Kwota: -50.00", false),
            ("50.00", "Rata - 50.00 zł", true),
            ("1250.00", "Kwota: 1250.00 zł", true),
            ("100 200", "600 100 200", true),
            ("telefon", "stary telefon", true),
            ("60", "Lipowa 60", true),
            ("1250", "1250,00", true),
        ] {
            let pole = Pole {
                wartosc: Some(jest.to_owned()),
                tajne: false,
                stan: None,
            };
            let dowod = st.dowod_wpisu(Some(&pole), chciane, true).unwrap();
            assert_eq!(dowod["confirmed"], potwierdzone, "{chciane} / {jest}: {dowod}");
        }
    }
}
