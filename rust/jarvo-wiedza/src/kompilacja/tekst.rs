//! Pomocnicze funkcje tekstowe kompilacji skarbca: czyszczenie treści modelu, partie lustra pamięci,
//! parsowanie JSON z odpowiedzi, zdania i rdzenie słów (port z `wiedza/kompilacja.py`).

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::system::{py_isspace, py_split, py_strip};
use jarvo_fundament::tekst::linie;

use jarvo_skarbiec::skarbiec::{Notatka, STOPSLOWA, bez_gen, bez_ogonkow};

static RE_H1: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*# [^\n]*\n").expect("RE_H1"));
static RE_BOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\*\*[^\n]*\*\*\s*\n").expect("RE_BOLD"));
static RE_POWIAZANE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^## Powiązane\s*$").expect("RE_POWIAZANE"));
static RE_WPIS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^- [\d-]+ · \w+ \w+: ").expect("RE_WPIS"));
static RE_OGROD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)^```(?:json)?\s*|\s*```$").expect("RE_OGROD"));
static RE_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w+").expect("RE_WORD"));
static RE_DATA_POCZ_M: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\d{4}-\d{2}-\d{2}: ").expect("RE_DATA_POCZ_M"));
static RE_DATA_POCZ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}: ").expect("RE_DATA_POCZ"));
static RE_SZCZEGOLY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"[+-]?\d+(?:[.,:/-]\d+)*%?|\b(?i:nie|nigdy|bez|brak|not|never|no|without|cannot)\b|(?i:n['’]t)\b|\b[A-Z]\b",
    )
    .expect("RE_SZCZEGOLY")
});

/// `str(x or "")` dla wartości z JSON-a.
pub(super) fn tekst_lub_pusty(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => String::new(),
    }
}

/// `str(x or domysl)`.
pub(super) fn tekst_truthy_lub(v: Option<&Value>, domysl: &str) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => domysl.to_owned(),
    }
}

/// `" ".join(s.split())`.
pub(crate) fn normalizuj_spacje(s: &str) -> String {
    py_split(s).collect::<Vec<_>>().join(" ")
}

/// Pierwsze `n` znaków (Python `s[:n]`).
pub(crate) fn skroc(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `*(v or [])` dla wartości z JSON-a (lista, napis iterowany po znakach, słownik po kluczach).
pub(super) fn iter_unpack(v: Option<&Value>) -> Vec<Value> {
    let Some(x) = v else {
        return Vec::new();
    };
    if !prawdziwa(x) {
        return Vec::new();
    }
    match x {
        Value::Array(a) => a.clone(),
        Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
        Value::Object(o) => o.keys().map(|k| Value::String(k.clone())).collect(),
        _ => Vec::new(),
    }
}

/// Ścieżka pliku notatki z wyniku modelu: bez ukośników na końcach, bez `.md` i bez sekcji. Długa notatka stoi
/// w indeksie jako `folder/notatka#Sekcja`, a plik na dysku to zawsze `folder/notatka`.
pub(super) fn prop_sciezki(wynik: &Map<String, Value>) -> String {
    let s = tekst_lub_pusty(wynik.get("sciezka"));
    let przycieta = py_strip(&s);
    let bez_ukosnikow = bez_sekcji(przycieta.trim_matches('/')).trim_end_matches('/');
    match bez_ukosnikow.strip_suffix(".md") {
        Some(bez) => bez.to_owned(),
        None => bez_ukosnikow.to_owned(),
    }
}

/// Ścieżka z indeksu bez części `#Sekcja`.
pub(crate) fn bez_sekcji(sciezka: &str) -> &str {
    sciezka.split_once('#').map_or(sciezka, |(plik, _)| plik)
}

/// Plik notatki kandydata (bez sekcji).
pub(crate) fn plik_kandydata(k: &Value) -> &str {
    bez_sekcji(k.get("sciezka").and_then(Value::as_str).unwrap_or(""))
}

/// `bez_ramy(t)` z `kompilacja.py`: bez nagłówka `# …`, pogrubionego streszczenia i sekcji „Powiązane”.
pub(crate) fn bez_ramy(t: &str) -> String {
    let t = RE_H1.replace(t, "");
    let t = RE_BOLD.replace(&t, "");
    let czesc: &str = match RE_POWIAZANE.find(&t) {
        Some(m) => &t[..m.start()],
        None => t.as_ref(),
    };
    py_strip(czesc).to_owned()
}

/// Pozycja nagłówka `^## Powiązane\s*$` (tryb wieloliniowy) w treści.
pub(super) fn znajdz_powiazane(t: &str) -> Option<usize> {
    RE_POWIAZANE.find(t).map(|m| m.start())
}

/// `_wpisy_lustra(tresc)`: wpisy ze szkicu lustra pamięci (punkt `- …` z wciętymi liniami kontynuacji).
pub(crate) fn wpisy_lustra(tresc: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for linia in linie(tresc) {
        if linia.starts_with("- ") {
            out.push(RE_WPIS.replace(linia, "").into_owned());
        } else if !out.is_empty()
            && linia.starts_with("  ")
            && let Some(ostatni) = out.last_mut()
        {
            ostatni.push('\n');
            ostatni.push_str(&linia[2..]);
        }
    }
    out
}

/// `_partie_lustra(tresc, limit)`: treść lustra pamięci w partiach do `limit` znaków, dzielona po całych wpisach.
pub(crate) fn partie_lustra(tresc: &str, limit: usize) -> Vec<String> {
    let mut bloki: Vec<String> = Vec::new();
    for linia in linie(tresc) {
        if linia.starts_with("- ") || bloki.is_empty() {
            bloki.push(linia.to_owned());
        } else if let Some(ostatni) = bloki.last_mut() {
            ostatni.push('\n');
            ostatni.push_str(linia);
        }
    }
    let mut partie: Vec<String> = Vec::new();
    let mut biezaca = String::new();
    if limit == 0 {
        return partie;
    }
    for blok in bloki {
        let znaki: Vec<char> = blok.chars().collect();
        for kawalek in znaki.chunks(limit) {
            let k: String = kawalek.iter().collect();
            if !biezaca.is_empty() && biezaca.chars().count() + 1 + k.chars().count() > limit {
                partie.push(biezaca);
                biezaca = k;
            } else if !biezaca.is_empty() {
                biezaca.push('\n');
                biezaca.push_str(&k);
            } else {
                biezaca = k;
            }
        }
    }
    if !biezaca.is_empty() {
        partie.push(biezaca);
    }
    partie
}

/// `_json_z_odpowiedzi(text)`: słownik z `wyniki` (albo pojedynczy wynik z `decyzja`) z odpowiedzi modelu.
pub(crate) fn json_z_odpowiedzi(text: &str) -> Option<Map<String, Value>> {
    if text.is_empty() {
        return None;
    }
    let t = py_strip(text);
    let t = RE_OGROD.replace_all(t, "").into_owned();
    let mut kandydaci: Vec<&str> = vec![t.as_str()];
    let drugi = match (t.find('{'), t.rfind('}')) {
        (Some(o), Some(c)) if c >= o => &t[o..=c],
        (Some(_), Some(_)) => "",
        _ => "",
    };
    kandydaci.push(drugi);
    for kandydat in kandydaci {
        if kandydat.is_empty() {
            continue;
        }
        let Ok(d) = serde_json::from_str::<Value>(kandydat) else {
            continue;
        };
        let Value::Object(d) = d else {
            continue;
        };
        if matches!(d.get("wyniki"), Some(Value::Array(_))) {
            return Some(d);
        }
        if d.get("decyzja").is_some_and(prawdziwa) {
            let mut m = Map::new();
            m.insert("wyniki".to_owned(), Value::Array(vec![Value::Object(d)]));
            return Some(m);
        }
    }
    None
}

fn int_python_tekst(s: &str) -> Option<i64> {
    let t = py_strip(s);
    if t.is_empty() {
        return None;
    }
    if let Ok(n) = t.parse::<i64>() {
        return Some(n);
    }
    if t.contains('_') {
        let poprawne = !t.starts_with('_')
            && !t.ends_with('_')
            && !t.contains("__")
            && t.chars()
                .all(|c| c == '_' || c == '+' || c == '-' || c.is_ascii_digit());
        if poprawne {
            let czysty: String = t.chars().filter(|c| *c != '_').collect();
            if let Ok(n) = czysty.parse::<i64>() {
                return Some(n);
            }
        }
    }
    None
}

/// `_liczba(x)`: licznik z frontmatteru szkicu; zły zapis to zero.
pub(crate) fn liczba(v: Option<&Value>) -> i64 {
    let Some(x) = v else {
        return 0;
    };
    if !prawdziwa(x) {
        return 0;
    }
    match x {
        Value::Bool(b) => i64::from(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i.max(0)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).unwrap_or(i64::MAX).max(0)
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() { (f.trunc() as i64).max(0) } else { 0 }
            } else {
                0
            }
        }
        Value::String(s) => int_python_tekst(s).unwrap_or(0).max(0),
        _ => 0,
    }
}

/// `wystapienia(fm)` z `wiedza.py`.
pub(super) fn wystapienia(fm: &Map<String, Value>) -> i64 {
    let s = match fm.get("wystapienia") {
        None | Some(Value::Null) => "0".to_owned(),
        Some(x) if !prawdziwa(x) => "0".to_owned(),
        Some(x) => tekst_pythona(x),
    };
    int_python_tekst(&s).unwrap_or(0).max(0)
}

/// `_zdania(tekst)`: zdania rozdzielone po `.`, `!`, `?` i białych znakach.
pub(crate) fn zdania(tekst: &str) -> Vec<String> {
    let s = normalizuj_spacje(tekst);
    let mut out: Vec<String> = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    while i < s.len() {
        let Some(c) = s[i..].chars().next() else {
            break;
        };
        let dl = c.len_utf8();
        if matches!(c, '.' | '!' | '?') {
            let next = i + dl;
            let nastepny_znak = s[next..].chars().next();
            if nastepny_znak.is_some_and(py_isspace) {
                out.push(s[start..next].to_owned());
                let mut j = next;
                while j < s.len() {
                    let Some(nc) = s[j..].chars().next() else {
                        break;
                    };
                    if py_isspace(nc) {
                        j += nc.len_utf8();
                    } else {
                        break;
                    }
                }
                start = j;
                i = j;
                continue;
            }
        }
        i += dl;
    }
    out.push(s[start..].to_owned());
    out
}

/// `_rdzenie(s)`: rdzenie słów (5 pierwszych liter bez ogonków, bez stopsłów).
pub(crate) fn rdzenie(s: &str) -> HashSet<String> {
    let zlozone = bez_ogonkow(s).to_lowercase();
    let mut out: HashSet<String> = HashSet::new();
    for m in RE_WORD.find_iter(&zlozone) {
        let w = m.as_str();
        if w.chars().count() >= 2 && !STOPSLOWA.contains(w) {
            out.insert(w.chars().take(5).collect());
        }
    }
    out
}

/// `tresc_wlasciwa(n)`: treść notatki bez nagłówka, pogrubionego streszczenia, bloków GEN i „Powiązane”.
pub(super) fn tresc_wlasciwa(n: &Notatka) -> String {
    bez_ramy(&bez_gen(&n.tresc))
}

pub(crate) fn szczegoly(z: &str) -> Vec<String> {
    RE_SZCZEGOLY.find_iter(z).map(|m| m.as_str().to_lowercase()).collect()
}

/// Korekta zmienia stan ze streszczenia: ma inną liczbę albo przeczenie, w większości inne słowa albo choć jedno słowo
/// zamienione na inne („Shopify” zamiast „WooCommerce” w długim zdaniu). Samo dopowiedzenie do tego samego zdania to nie zmiana.
pub(super) fn zmienia_streszczenie(n: &Notatka, nowe: &str) -> bool {
    let (stare, r) = (rdzenie(&n.streszczenie), rdzenie(nowe));
    let wspolne = r.intersection(&stare).count();
    szczegoly(&n.streszczenie) != szczegoly(nowe)
        || (wspolne as f64) < 0.8 * r.len() as f64
        || (wspolne < r.len() && wspolne < stare.len())
}

/// Nowe zdanie powtarza stare: ma 80% jego słów i żadne słowo nie zostało zamienione na inne. „Zdjęcia robi Marek”
/// po „Zdjęcia robi Kasia” to zmiana, a nie powtórka, choć różni je jedno słowo: każde ma słowo, którego nie ma drugie.
pub(crate) fn to_samo_zdanie(nowe: &HashSet<String>, stare: &HashSet<String>) -> bool {
    let wspolne = nowe.intersection(stare).count();
    wspolne as f64 >= 0.8 * nowe.len() as f64 && (wspolne == nowe.len() || wspolne == stare.len())
}

/// Zdania treści, których notatka jeszcze nie ma.
pub(super) fn nowe_zdania(n: &Notatka, tresc: &str) -> Vec<String> {
    let body = RE_DATA_POCZ_M.replace_all(&tresc_wlasciwa(n), "").into_owned();
    let mut stare: Vec<(Vec<String>, HashSet<String>)> = Vec::new();
    for z in zdania(&n.streszczenie).into_iter().chain(zdania(&body)) {
        if !z.is_empty() {
            stare.push((szczegoly(&z), rdzenie(&z)));
        }
    }
    let mut out: Vec<String> = Vec::new();
    for z in zdania(tresc) {
        let r = rdzenie(&z);
        let dane = szczegoly(&z);
        if r.is_empty() && dane.is_empty() {
            continue;
        }
        let duplikat = stare.iter().any(|(d, s)| d == &dane && to_samo_zdanie(&r, s));
        if !duplikat {
            out.push(z);
        }
    }
    out
}

/// `_dopisz_zdania(n, nowe, data, opis, dawny)`; `angielski`: dopisek o poprzednim streszczeniu w języku właściciela.
/// `cudze`: zdania nie są od właściciela, a notatka to jego decyzja: dopisują się z datą, ale streszczenie decyzji
/// zostaje, także gdy nowe zdanie mówi o tym samym.
pub(super) fn dopisz_zdania(
    n: &Notatka,
    nowe: &[String],
    data: &str,
    opis: &str,
    dawny: bool,
    cudze: bool,
    angielski: bool,
) -> (String, String) {
    let stary = n.streszczenie.clone();
    let mut tresc = tresc_wlasciwa(n);
    let mut opis = opis.to_owned();
    if !dawny && !cudze && opis.is_empty() {
        let tematy: Vec<HashSet<String>> = zdania(&stary).iter().map(|z| rdzenie(z)).collect();
        for zdanie in nowe {
            let r = rdzenie(zdanie);
            if tematy.iter().any(|temat| {
                if temat.is_empty() {
                    return false;
                }
                let inter = r.intersection(temat).count();
                3 * inter >= 2 * r.len().max(temat.len())
            }) {
                opis = zdanie.clone();
                break;
            }
        }
    }
    if dawny || opis.is_empty() {
        opis = stary.clone();
    } else if !stary.is_empty() {
        let wczesniej = if angielski { "Previously" } else { "Wcześniej" };
        // Linie treści, które mówią stary stan, dostają ten sam znak co stare streszczenie: przypomnienie pomija
        // „Wcześniej: …”, więc dawna decyzja nie wraca jako aktywne zdanie pod nowym streszczeniem.
        let (r_stary, r_nowy) = (rdzenie(&stary), rdzenie(&opis));
        let (d_stary, d_nowy) = (szczegoly(&stary), szczegoly(&opis));
        tresc = tresc
            .lines()
            .map(|l| {
                let zdanie = RE_DATA_POCZ.replace(l.trim_start_matches(['-', '*', ' ']), "");
                let (r, d) = (rdzenie(&zdanie), szczegoly(&zdanie));
                let o_starym = !r.is_empty()
                    && d == d_stary
                    && 3 * r.intersection(&r_stary).count() >= 2 * r.len().max(r_stary.len());
                let o_nowym = d == d_nowy && to_samo_zdanie(&r, &r_nowy);
                let oznaczona = ["Wcześniej:", "Previously:", "Earlier:"]
                    .iter()
                    .any(|z| zdanie.starts_with(z));
                if o_starym && !o_nowym && !oznaczona {
                    format!("{wczesniej}: {l}")
                } else {
                    l.to_owned()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        if !tresc.contains(&stary) {
            tresc = format!("{wczesniej}: {stary}\n\n{tresc}");
        }
    }
    let dopisek = nowe.join(" ");
    let mut data = data.to_owned();
    if RE_DATA_POCZ.is_match(&dopisek) {
        data.clear();
    }
    let wynik = format!("{}\n\n{}{}", tresc.trim_end_matches(py_isspace), data, dopisek);
    (opis, py_strip(&wynik).to_owned())
}

/// `_tresc_notatki(tytul, streszczenie, tresc, linki, dodatek)`.
pub(super) fn tresc_notatki(tytul: &str, streszczenie: &str, tresc: &str, linki: &[String], dodatek: &str) -> String {
    let s = normalizuj_spacje(streszczenie);
    let s = s.trim_end_matches('.');
    let powiazane = if linki.is_empty() {
        "- (brak)".to_owned()
    } else {
        linki
            .iter()
            .map(|l| {
                let ostatni = l.rsplit('/').next().unwrap_or(l);
                let prefiks = if ostatni.starts_with("_hub-") { "hub: " } else { "" };
                format!("- {prefiks}[[{l}]]")
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    format!(
        "# {}\n\n**{}.**\n\n{}\n{}\n## Powiązane\n{}\n",
        py_strip(tytul),
        s,
        py_strip(tresc),
        dodatek,
        powiazane
    )
}

#[cfg(test)]
mod testy_sciezek {
    use super::*;
    use serde_json::json;

    #[test]
    fn sciezka_z_sekcja_wskazuje_plik_notatki() {
        for (od_modelu, plik) in [
            ("projekty/sklep#Cennik", "projekty/sklep"),
            ("/projekty/sklep.md#Cennik i dostawa/", "projekty/sklep"),
            ("projekty/sklep.md", "projekty/sklep"),
            ("user/decyzje o cenach", "user/decyzje o cenach"),
        ] {
            let wynik = json!({"sciezka": od_modelu});
            assert_eq!(prop_sciezki(wynik.as_object().unwrap()), plik, "{od_modelu}");
        }
        assert_eq!(
            plik_kandydata(&json!({"sciezka": "podmioty/młyn kaszuby#Ceny"})),
            "podmioty/młyn kaszuby"
        );
    }
}

#[cfg(test)]
mod testy_dopisania {
    use super::*;
    use serde_json::json;

    #[test]
    fn stary_stan_w_tresci_notatki_przestaje_byc_aktywny() {
        for (stare, w_tresci, nowe, obok, znak) in [
            (
                "Torty urodzinowe zamawia się 3 dni wcześniej",
                "2026-10-12: Torty urodzinowe zamawia się 3 dni wcześniej.",
                "Torty urodzinowe zamawia się 5 dni wcześniej.",
                "Zamówienia przyjmuje Ela.",
                "Wcześniej",
            ),
            (
                "Product photos for the online store are taken by Kate",
                "- 2026-10-12: Product photos for the online store are taken by Kate.",
                "Product photos for the online store are taken by Mark.",
                "The store opens in January.",
                "Previously",
            ),
        ] {
            let n = Notatka {
                sciezka: "user/ustalenie".to_owned(),
                tytul: "Ustalenie".to_owned(),
                streszczenie: stare.to_owned(),
                fm: Map::new(),
                tresc: format!("# Ustalenie\n\n**{stare}.**\n\n{w_tresci}\n{obok}\n"),
                linki: Vec::new(),
                slowa: 0,
                mtime: 0.0,
                rozmiar: 0,
            };
            let nowe_zd = [nowe.to_owned()];
            let (opis, tresc) = dopisz_zdania(&n, &nowe_zd, "2026-12-25: ", nowe, false, false, znak == "Previously");
            assert_eq!(opis, nowe);
            let linie: Vec<&str> = tresc.lines().collect();
            assert!(linie.contains(&format!("{znak}: {w_tresci}").as_str()), "{tresc}");
            assert!(linie.contains(&obok), "zdanie o czym innym zostaje aktywne: {tresc}");
            assert!(tresc.ends_with(&format!("2026-12-25: {nowe}")), "{tresc}");
            // przypomnienie: stare zdanie nie wraca, nowe i sąsiednie są do wzięcia
            let pytanie = crate::szukanie::rdzenie(stare);
            let widoczne: Vec<String> = crate::zdanie::pasujace(&pytanie, &tresc, "", 5, false)
                .into_iter()
                .map(|(_, z)| z)
                .collect();
            assert!(
                widoczne.iter().all(|z| !z.contains(w_tresci.trim_start_matches("- "))),
                "{widoczne:?}"
            );
            assert!(
                widoczne.iter().any(|z| z.contains(nowe.trim_end_matches('.'))),
                "{widoczne:?}"
            );
        }
    }

    #[test]
    fn zamiana_jednej_nazwy_to_zmiana_a_nie_powtorka() {
        let notatka = |streszczenie: &str| Notatka {
            sciezka: "projekty/sklep".to_owned(),
            tytul: "Sklep".to_owned(),
            streszczenie: streszczenie.to_owned(),
            fm: Map::new(),
            tresc: format!("# Sklep\n\n**{streszczenie}.**\n"),
            linki: Vec::new(),
            slowa: 0,
            mtime: 0.0,
            rozmiar: 0,
        };
        for (stare, zmiana, powtorka) in [
            (
                "Zdjęcia produktów do sklepu robi Kasia",
                "Zdjęcia produktów do sklepu robi Marek.",
                "Zdjęcia produktów do sklepu robi Kasia, jak dotąd.",
            ),
            (
                "Nowy sklep internetowy firmy Acme stawiamy na WooCommerce",
                "Nowy sklep internetowy firmy Acme stawiamy na Shopify.",
                "Sklep internetowy firmy Acme stawiamy na WooCommerce.",
            ),
            (
                "Product photos for the online store are taken by Kate",
                "Product photos for the online store are taken by Mark.",
                "Product photos for the store are taken by Kate.",
            ),
        ] {
            let n = notatka(stare);
            assert_eq!(nowe_zdania(&n, zmiana), [zmiana], "{zmiana}");
            assert!(nowe_zdania(&n, powtorka).is_empty(), "{powtorka}");
        }
    }

    #[test]
    fn cudze_zdanie_nie_podmienia_streszczenia_decyzji_wlasciciela() {
        let decyzja = Notatka {
            sciezka: "user/termin tortów".to_owned(),
            tytul: "Termin tortów".to_owned(),
            streszczenie: "Torty urodzinowe zamawia się 3 dni wcześniej".to_owned(),
            fm: json!({"typ": "decyzja"}).as_object().cloned().unwrap(),
            tresc: "# Termin tortów\n\n**Torty urodzinowe zamawia się 3 dni wcześniej.**\n\nUstalone w październiku.\n"
                .to_owned(),
            linki: Vec::new(),
            slowa: 0,
            mtime: 0.0,
            rozmiar: 0,
        };
        let ze_strony = ["Torty urodzinowe zamawia się 7 dni wcześniej.".to_owned()];
        let (opis, tresc) = dopisz_zdania(&decyzja, &ze_strony, "2026-12-25: ", "", false, true, false);
        assert_eq!(opis, decyzja.streszczenie, "streszczenie decyzji zostaje");
        assert!(
            tresc.ends_with("2026-12-25: Torty urodzinowe zamawia się 7 dni wcześniej."),
            "{tresc}"
        );
        assert!(!tresc.contains("Wcześniej:"), "{tresc}");
        // to samo zdanie od właściciela zmienia stan, a stary idzie do treści jako poprzedni
        let (opis, tresc) = dopisz_zdania(&decyzja, &ze_strony, "2026-12-25: ", "", false, false, false);
        assert_eq!(opis, ze_strony[0]);
        assert!(
            tresc.starts_with("Wcześniej: Torty urodzinowe zamawia się 3 dni wcześniej"),
            "{tresc}"
        );
    }
}
