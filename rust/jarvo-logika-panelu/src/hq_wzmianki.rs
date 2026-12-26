//! Wzmianki w rozmowie aplikacji Jarvo: `@uchwyt` na początku wiadomości wysyła ją wprost do agenta.
//!
//! Zasady (docs/HQ.md „Rozmowy”, bliźniak przeglądarki: hq/web/src/12-wzmianki.js, wspólne wektory testów
//! w tests/data/wzmianki.json):
//! - tylko wzmianki na początku wiadomości wybierają adresata; bez nich wiadomość idzie do koordynatora wątku
//!   (Jarvo); nic nie przechodzi na następną wiadomość (brak „przyklejonego” adresata);
//! - uchwyt i aliasy porównujemy po złożeniu (bez polskich znaków, małe litery): `@Łowca` = `@lowca`;
//! - słowa zarezerwowane (`@file:…`, `@all`) i nieznane uchwyty zostawiają tekst bez zmian;
//! - `@agent` w środku zdania nie wysyła, tylko daje ostrzeżenie (`srodek:<agent>`), a `@agent:x` w treści dostaje
//!   spację po dwukropku, żeby żadna platforma nie wzięła go za odwołanie do kontekstu;
//! - koordynator razem z innymi (`@jarvo @web …`): pracę dostaje tylko koordynator, a pozostali trafiają do treści
//!   jako dopisek (Jarvo rozdzieli pracę kartami).
//!
//! Rdzeń bez Pythona: tekst to zwykły napis Rusta, a aliasy i nazwy to mapy napisów.

use std::collections::{HashMap, HashSet};

use jarvo_fundament::system::{py_isspace, py_strip};
pub use jarvo_fundament::tekst::zloz;

/// Znaki uchwytu: litery i cyfry Unicode, `_` i `-`.
pub(crate) const ZNAK_UCHWYTU: &str = r"[\w-]";
/// Wzór uchwytu profilu (`UCHWYT_RE`): mała litera, potem od 1 do 15 małych liter lub cyfr.
pub(crate) const WZOR_UCHWYTU: &str = r"^[a-z][a-z0-9]{1,15}$";
/// Rodzaje odwołań Hermesa do kontekstu (`@file:…`, `@url:…`) i słowa „do wszystkich”: nigdy nie są wzmianką.
pub(crate) const ZAREZERWOWANE: [&str; 10] = [
    "all", "everyone", "wszyscy", "here", "diff", "staged", "file", "folder", "git", "url",
];
/// Koordynator wątku domyślnie.
pub(crate) const KOORDYNATOR: &str = "jarvo";
/// Powyżej tylu adresatów aplikacja pyta o potwierdzenie (ostrzeżenie `wielu:<n>`).
pub(crate) const WIELU: usize = 3;

/// Wynik parsowania jednej wiadomości (w Pythonie dataclass `Wynik`, zamrożony).
#[derive(Debug, Clone)]
pub struct Wynik {
    /// Nazwy profili w kolejności, bez powtórzeń.
    pub adresaci: Vec<String>,
    /// Adresaci bez koordynatora (tryb „bezpośrednio”, bez karty).
    pub bezposrednio: Vec<String>,
    /// Tekst do wysłania (bez wiodących wzmianek, oczyszczony, przycięty).
    pub tresc: String,
    /// Były wiodące wzmianki (UI: „Do: Web · tylko ta wiadomość”).
    pub wiodace: bool,
    /// pusta_tresc | nieznany:<w> | zarezerwowane:<w> | srodek:<agent> | wielu:<n> | koordynuje:<a,b>.
    pub ostrzezenia: Vec<String>,
}

fn znak_slowa(c: char) -> bool {
    c == '_' || c == '-' || jarvo_fundament::tekst::alfanumeryczny(c)
}

fn slowo_pelne(s: &str) -> bool {
    !s.is_empty() && s.chars().all(znak_slowa)
}

/// `_SLOWO.match(tekst, od)` na liście znaków: słowo uchwytu od pozycji `od` i pozycja jego końca.
fn dopasuj_slowo(znaki: &[char], od: usize) -> Option<(String, usize)> {
    let mut koniec = od;
    while koniec < znaki.len() && znak_slowa(znaki[koniec]) {
        koniec += 1;
    }
    if koniec == od {
        None
    } else {
        Some((znaki[od..koniec].iter().collect(), koniec))
    }
}

/// Tytuł pierwszego znaku jak `str.capitalize` w Pythonie: tytuł Unicode, nie zawsze wielka litera.
fn tytul(c: char) -> String {
    let kod = u32::from(c);
    if matches!(kod, 0x10D0..=0x10FA | 0x10FD..=0x10FF) {
        return c.to_string();
    }
    match kod {
        0x00DF => "Ss".to_owned(),
        0x01C4..=0x01C6 => '\u{1c5}'.to_string(),
        0x01C7..=0x01C9 => '\u{1c8}'.to_string(),
        0x01CA..=0x01CC => '\u{1cb}'.to_string(),
        0x01F1..=0x01F3 => '\u{1f2}'.to_string(),
        0x0587 => "\u{535}\u{582}".to_owned(),
        0x1F80..=0x1FAF => char::from_u32(kod | 8).unwrap().to_string(),
        0x1FB2 => "\u{1fba}\u{345}".to_owned(),
        0x1FB3 | 0x1FBC => '\u{1fbc}'.to_string(),
        0x1FB4 => "\u{386}\u{345}".to_owned(),
        0x1FB7 => "\u{391}\u{342}\u{345}".to_owned(),
        0x1FC2 => "\u{1fca}\u{345}".to_owned(),
        0x1FC3 | 0x1FCC => '\u{1fcc}'.to_string(),
        0x1FC4 => "\u{389}\u{345}".to_owned(),
        0x1FC7 => "\u{397}\u{342}\u{345}".to_owned(),
        0x1FF2 => "\u{1ffa}\u{345}".to_owned(),
        0x1FF3 | 0x1FFC => '\u{1ffc}'.to_string(),
        0x1FF4 => "\u{38f}\u{345}".to_owned(),
        0x1FF7 => "\u{3a9}\u{342}\u{345}".to_owned(),
        0xFB00..=0xFB06 => ["Ff", "Fi", "Fl", "Ffi", "Ffl", "St", "St"][(kod - 0xFB00) as usize].to_owned(),
        0xFB13..=0xFB17 => [
            "\u{544}\u{576}",
            "\u{544}\u{565}",
            "\u{544}\u{56b}",
            "\u{54e}\u{576}",
            "\u{544}\u{56d}",
        ][(kod - 0xFB13) as usize]
            .to_owned(),
        _ => c.to_uppercase().collect(),
    }
}

/// `str.capitalize` z Pythona: pierwszy znak jako tytuł, reszta małymi literami (z kontekstem sigmy).
pub fn kapitalizuj(tekst: &str) -> String {
    let Some(pierwszy) = tekst.chars().next() else {
        return String::new();
    };
    let dolne = tekst.to_lowercase();
    let pierwsze_dolne: String = pierwszy.to_lowercase().collect();
    let mut wynik = tytul(pierwszy);
    if let Some(reszta) = dolne.strip_prefix(&pierwsze_dolne) {
        wynik.push_str(reszta);
    } else {
        wynik.push_str(&tekst.chars().skip(1).collect::<String>().to_lowercase());
    }
    wynik
}

/// `_granica_przed(tekst, i)`: początek, spacja albo przecinek przed pozycją `i` (indeks znaku).
fn granica_przed(znaki: &[char], i: usize) -> bool {
    i == 0 || znaki.get(i - 1).is_some_and(|&z| py_isspace(z) || z == ',')
}

/// `_granica_po(tekst, j)`: koniec, spacja albo znak z `,:` po pozycji `j` (indeks znaku).
fn granica_po(znaki: &[char], j: usize) -> bool {
    j >= znaki.len() || py_isspace(znaki[j]) || znaki[j] == ',' || znaki[j] == ':'
}

/// Złożone aliasy jednego agenta: z surowych napisów (`aliasy` z fleet.json albo uchwyt i nazwa profilu).
/// Słowa bez znaków uchwytu i powtórki odpadają, kolejność zostaje.
pub(crate) fn aliasy_agenta(surowe: &[String]) -> Vec<String> {
    let mut wynik: Vec<String> = Vec::new();
    for x in surowe {
        let a = zloz(x);
        if !a.is_empty() && slowo_pelne(&a) && !wynik.contains(&a) {
            wynik.push(a);
        }
    }
    wynik
}

/// `{złożony alias: nazwa profilu}` z listy `(surowe aliasy, nazwa profilu)` w kolejności wstawiania.
/// Słowa zarezerwowane nie trafiają do mapy, przy powtórce wygrywa pierwszy agent.
pub fn mapa_aliasow(agenci: &[(Vec<String>, String)]) -> Vec<(String, String)> {
    let mut mapa: Vec<(String, String)> = Vec::new();
    for (surowe, nazwa) in agenci {
        for alias in aliasy_agenta(surowe) {
            if ZAREZERWOWANE.contains(&alias.as_str()) {
                continue;
            }
            if !mapa.iter().any(|(klucz, _)| klucz == &alias) {
                mapa.push((alias, nazwa.clone()));
            }
        }
    }
    mapa
}

/// Nazwa wyświetlana agenta: `nazwy[agent]`, gdy mapa ma niepustą wartość, inaczej
/// `agent.removeprefix("jarvo-").capitalize()`.
pub(crate) fn nazwa(agent: &str, nazwy: Option<&HashMap<String, String>>) -> String {
    if let Some(nazwy) = nazwy
        && let Some(wartosc) = nazwy.get(agent)
        && !wartosc.is_empty()
    {
        return wartosc.clone();
    }
    kapitalizuj(agent.strip_prefix("jarvo-").unwrap_or(agent))
}

/// Treść z `@alias:x` → `@alias: x` (znane aliasy) i lista agentów wspomnianych w środku (`srodek:`).
pub(crate) fn wzmianki_w_tresci(
    tresc: &str,
    aliasy: &HashMap<String, String>,
    pomin: &HashSet<String>,
) -> (String, Vec<String>) {
    let znaki: Vec<char> = tresc.chars().collect();
    let n = znaki.len();
    let mut wyjscie = String::new();
    let mut srodek: Vec<String> = Vec::new();
    let mut i = 0usize;
    loop {
        let k = znaki[i..].iter().position(|&z| z == '@').map(|w| i + w);
        let Some(k) = k else {
            wyjscie.extend(znaki[i..].iter().copied());
            break;
        };
        if let Some((w, koniec)) = dopasuj_slowo(&znaki, k + 1)
            && granica_przed(&znaki, k)
            && granica_po(&znaki, koniec)
        {
            let klucz = zloz(&w);
            let agent = aliasy.get(&klucz).filter(|a| !a.is_empty());
            let mut j = koniec;
            wyjscie.extend(znaki[i..j].iter().copied());
            if let Some(agent) = agent {
                if !pomin.contains(agent) && !srodek.contains(agent) {
                    srodek.push(agent.clone());
                }
                if j < n && znaki[j] == ':' && j + 1 < n && !py_isspace(znaki[j + 1]) {
                    wyjscie.push_str(": ");
                    j += 1;
                }
            }
            i = j;
            continue;
        }
        wyjscie.extend(znaki[i..=k].iter().copied());
        i = k + 1;
    }
    (wyjscie, srodek)
}

/// Adresaci i treść jednej wiadomości. Bezstanowe: brak wiodących wzmianek = koordynator wątku.
pub fn parsuj(
    tekst: &str,
    aliasy: &HashMap<String, String>,
    koordynator: &str,
    nazwy: Option<&HashMap<String, String>>,
) -> Wynik {
    let znaki: Vec<char> = tekst.chars().collect();
    let n = znaki.len();
    let mut i = 0usize;
    while i < n && py_isspace(znaki[i]) {
        i += 1;
    }
    let mut agenci: Vec<String> = Vec::new();
    let mut ostrzezenia: Vec<String> = Vec::new();
    let mut reszta_od = 0usize;
    while i < n && znaki[i] == '@' && granica_przed(&znaki, i) {
        let Some((w, koniec)) = dopasuj_slowo(&znaki, i + 1) else {
            break;
        };
        if !granica_po(&znaki, koniec) {
            break;
        }
        let klucz = zloz(&w);
        if ZAREZERWOWANE.contains(&klucz.as_str()) {
            ostrzezenia.push(format!("zarezerwowane:{w}"));
            break;
        }
        let Some(agent) = aliasy.get(&klucz).filter(|a| !a.is_empty()).cloned() else {
            ostrzezenia.push(format!("nieznany:{w}"));
            break;
        };
        if !agenci.contains(&agent) {
            agenci.push(agent);
        }
        let mut j = koniec;
        if j < n && znaki[j] == ':' {
            j += 1;
        }
        while j < n && (znaki[j] == ',' || py_isspace(znaki[j])) {
            j += 1;
        }
        i = j;
        reszta_od = j;
    }
    let wiodace = !agenci.is_empty();
    let reszta = if wiodace { &znaki[reszta_od..] } else { &znaki[..] };
    let tresc_poczatkowa: String = reszta.iter().collect();
    let mut tresc = py_strip(&tresc_poczatkowa).to_owned();
    let mut adresaci: Vec<String> = if wiodace { agenci } else { vec![koordynator.to_owned()] };
    let pomin: HashSet<String> = adresaci.iter().cloned().collect();
    let (nowa_tresc, srodek) = wzmianki_w_tresci(&tresc, aliasy, &pomin);
    tresc = py_strip(&nowa_tresc).to_owned();
    if tresc.is_empty() {
        ostrzezenia.push("pusta_tresc".to_owned());
    }
    if adresaci.len() > 1 && adresaci.iter().any(|a| a == koordynator) {
        let inni: Vec<String> = adresaci.iter().filter(|a| *a != koordynator).cloned().collect();
        adresaci = vec![koordynator.to_owned()];
        if !tresc.is_empty() {
            let nazwy_inni: Vec<String> = inni.iter().map(|a| nazwa(a, nazwy)).collect();
            tresc.push_str("\n\n(Właściciel chce w tym udziału: ");
            tresc.push_str(&nazwy_inni.join(", "));
            tresc.push_str(".)");
        }
        ostrzezenia.push(format!("koordynuje:{}", inni.join(",")));
    }
    for a in &srodek {
        if !adresaci.contains(a) {
            ostrzezenia.push(format!("srodek:{a}"));
        }
    }
    if adresaci.len() > WIELU {
        ostrzezenia.push(format!("wielu:{}", adresaci.len()));
    }
    let bezposrednio: Vec<String> = adresaci.iter().filter(|a| *a != koordynator).cloned().collect();
    Wynik {
        adresaci,
        bezposrednio,
        tresc,
        wiodace,
        ostrzezenia,
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    fn napisy(lista: &[&str]) -> Vec<String> {
        lista.iter().map(|s| (*s).to_owned()).collect()
    }

    fn mapa(pary: &[(&str, &str)]) -> HashMap<String, String> {
        pary.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    #[test]
    fn normalizacja() {
        assert_eq!(zloz("ło\u{301}dz\u{301}"), "lodz");
        assert_eq!(zloz("İ"), "i");
        assert_eq!(zloz("Straße"), "straße");
        assert_eq!(zloz(""), "");
    }

    #[test]
    fn aliasy_agenta_filtruje_i_usuwa_powtorki() {
        assert_eq!(
            aliasy_agenta(&napisy(&["All", "Ala", "ala", "Zły Uchwyt", "", "--"])),
            napisy(&["all", "ala", "--"])
        );
        assert_eq!(aliasy_agenta(&napisy(&["a", "A", "á", "b"])), napisy(&["a", "b"]));
        assert!(aliasy_agenta(&[]).is_empty());
    }

    #[test]
    fn mapa_aliasow_kolejnosc_i_puste() {
        let agenci = vec![
            (napisy(&["web", "jarvo-web"]), "jarvo-web".to_owned()),
            (napisy(&["wideograf", "wideo"]), "jarvo-wideo".to_owned()),
            (napisy(&["web"]), "jarvo-inny".to_owned()),
        ];
        assert_eq!(
            mapa_aliasow(&agenci),
            vec![
                ("web".to_owned(), "jarvo-web".to_owned()),
                ("jarvo-web".to_owned(), "jarvo-web".to_owned()),
                ("wideograf".to_owned(), "jarvo-wideo".to_owned()),
                ("wideo".to_owned(), "jarvo-wideo".to_owned()),
            ]
        );
        assert!(mapa_aliasow(&[]).is_empty());
        assert!(mapa_aliasow(&[(Vec::new(), "pusty".to_owned())]).is_empty());
    }

    #[test]
    fn nazwa_tytuly_unicode_jak_w_pythonie() {
        let nazwy = mapa(&[("jarvo-web", "Web"), ("test-e2e-a", "")]);
        assert_eq!(nazwa("jarvo-web", Some(&nazwy)), "Web");
        assert_eq!(nazwa("jarvo-web", None), "Web");
        assert_eq!(nazwa("test-e2e-a", Some(&nazwy)), "Test-e2e-a");
        assert_eq!(nazwa("JARVO-WEB", None), "Jarvo-web");
        assert_eq!(nazwa("jarvo-", None), "");
        assert_eq!(nazwa("ßeta", None), "Sseta");
        assert_eq!(nazwa("jarvo-ßeta", None), "Sseta");
        assert_eq!(nazwa("ǳeta", None), "ǲeta");
        assert_eq!(nazwa("Ǆeta", None), "ǅeta");
        assert_eq!(nazwa("ǅeta", None), "ǅeta");
        assert_eq!(nazwa("ᾀ", None), "ᾈ");
        assert_eq!(nazwa("ა", None), "ა");
        assert_eq!(nazwa("ﬀ", None), "Ff");
        assert_eq!(nazwa("ΑΣ", None), "Ας");
    }

    #[test]
    fn parsuj_biale_znaki_i_pusta_tresc() {
        let aliasy = mapa(&[("jarvo", "jarvo"), ("web", "jarvo-web"), ("studio", "jarvo-studio")]);
        let wynik = parsuj("\u{1c}@web\u{1c}zrób", &aliasy, KOORDYNATOR, None);
        assert_eq!(wynik.adresaci, napisy(&["jarvo-web"]));
        assert_eq!(wynik.bezposrednio, napisy(&["jarvo-web"]));
        assert_eq!(wynik.tresc, "zrób");
        assert!(wynik.wiodace);
        assert!(wynik.ostrzezenia.is_empty());

        let wynik = parsuj("", &aliasy, KOORDYNATOR, None);
        assert_eq!(wynik.adresaci, napisy(&["jarvo"]));
        assert!(wynik.bezposrednio.is_empty());
        assert_eq!(wynik.tresc, "");
        assert!(!wynik.wiodace);
        assert_eq!(wynik.ostrzezenia, napisy(&["pusta_tresc"]));

        let wynik = parsuj("@jarvo @web", &aliasy, KOORDYNATOR, None);
        assert_eq!(wynik.adresaci, napisy(&["jarvo"]));
        assert_eq!(wynik.tresc, "");
        assert_eq!(wynik.ostrzezenia, napisy(&["pusta_tresc", "koordynuje:jarvo-web"]));
    }

    #[test]
    fn parsuj_koniec_uchwytu_i_dwukropek() {
        let aliasy = mapa(&[("web", "jarvo-web"), ("studio", "jarvo-studio")]);
        let wynik = parsuj("@web! zrób", &aliasy, KOORDYNATOR, None);
        assert_eq!(wynik.adresaci, napisy(&["jarvo"]));
        assert_eq!(wynik.tresc, "@web! zrób");
        assert!(wynik.ostrzezenia.is_empty());

        let wynik = parsuj("@web:", &aliasy, KOORDYNATOR, None);
        assert_eq!(wynik.adresaci, napisy(&["jarvo-web"]));
        assert_eq!(wynik.tresc, "");
        assert_eq!(wynik.ostrzezenia, napisy(&["pusta_tresc"]));
    }

    #[test]
    fn parsuj_koordynator_z_innymi_bez_mapy_nazw() {
        let aliasy = mapa(&[("jarvo", "jarvo"), ("web", "jarvo-web"), ("studio", "jarvo-studio")]);
        let wynik = parsuj("@jarvo @web @studio zrób", &aliasy, KOORDYNATOR, None);
        assert_eq!(wynik.adresaci, napisy(&["jarvo"]));
        assert_eq!(wynik.tresc, "zrób\n\n(Właściciel chce w tym udziału: Web, Studio.)");
        assert_eq!(wynik.ostrzezenia, napisy(&["koordynuje:jarvo-web,jarvo-studio"]));
    }

    /// Te same wektory sprawdza przeglądarka (tests/js/hq_front.test.cjs).
    #[test]
    fn wspolne_wektory_wzmianek() {
        use serde_json::Value;
        let dane: Value = serde_json::from_str(include_str!("../../../tests/data/wzmianki.json")).unwrap();
        let tekst = |v: &Value| v.as_str().unwrap().to_owned();
        // bez listy aliasów agenta woła uchwyt i nazwa, jak w panelu
        let aliasy_z = |a: &Value| match a["aliasy"].as_array() {
            Some(lista) => lista.iter().map(tekst).collect(),
            None => vec![tekst(&a["handle"]), tekst(&a["name"])],
        };
        let mut sprawdzone = 0;
        for wektor in dane["wektory"].as_array().unwrap() {
            let agenci: Vec<&Value> = [&dane["agenci"], &wektor["dodatkowi"]]
                .into_iter()
                .filter_map(Value::as_array)
                .flatten()
                .collect();
            let pary: Vec<_> = agenci.iter().map(|a| (aliasy_z(a), tekst(&a["name"]))).collect();
            let aliasy: HashMap<_, _> = mapa_aliasow(&pary).into_iter().collect();
            let nazwy = agenci.iter().map(|a| (tekst(&a["name"]), tekst(&a["nazwa"]))).collect();
            let koordynator = wektor["koordynator"].as_str().unwrap_or(KOORDYNATOR);
            let wiadomosci = wektor["sekwencja"]
                .as_array()
                .map_or(std::slice::from_ref(wektor), Vec::as_slice);
            for w in wiadomosci {
                let wynik = parsuj(w["tekst"].as_str().unwrap(), &aliasy, koordynator, Some(&nazwy));
                let jest = serde_json::json!({
                    "tekst": w["tekst"], "adresaci": wynik.adresaci, "bezposrednio": wynik.bezposrednio,
                    "tresc": wynik.tresc, "wiodace": wynik.wiodace, "ostrzezenia": wynik.ostrzezenia,
                });
                for (pole, wartosc) in jest.as_object().unwrap() {
                    assert_eq!(wartosc, &w[pole], "wektor {}, pole {pole}", wektor["nr"]);
                }
                sprawdzone += 1;
            }
        }
        assert!(sprawdzone >= 35, "{sprawdzone}");
    }

    #[test]
    fn wzmianki_w_tresci_bez_znanego_aliasu() {
        let aliasy = mapa(&[("web", "jarvo-web"), ("pusty", "")]);
        let pomin = HashSet::from(["jarvo-web".to_owned()]);
        let (tresc, srodek) = wzmianki_w_tresci("sprawdź @pusty:x @web:y", &aliasy, &pomin);
        assert_eq!(tresc, "sprawdź @pusty:x @web: y");
        assert!(srodek.is_empty());
    }
}
