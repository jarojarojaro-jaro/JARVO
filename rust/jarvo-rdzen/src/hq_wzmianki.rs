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
//! Rdzeń bez Pythona: wiązanie `jarvo-py` tłumaczy mapy, listy i wyjątki Pythona na proste typy tego modułu.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Znaki uchwytu w wyrażeniu `_SLOWO`: litery i cyfry Unicode, `_` i `-`.
pub const ZNAK_UCHWYTU: &str = r"[\w-]";
/// Wzór uchwytu profilu (`UCHWYT_RE`): mała litera, potem od 1 do 15 małych liter lub cyfr.
pub const WZOR_UCHWYTU: &str = r"^[a-z][a-z0-9]{1,15}$";
/// Wzór słowa uchwytu (`_SLOWO`): co najmniej jeden znak z `ZNAK_UCHWYTU`.
pub const WZOR_SLOWA: &str = r"[\w-]+";
/// Rodzaje odwołań Hermesa do kontekstu (`@file:…`, `@url:…`) i słowa „do wszystkich”: nigdy nie są wzmianką.
pub const ZAREZERWOWANE: [&str; 10] = [
    "all", "everyone", "wszyscy", "here", "diff", "staged", "file", "folder", "git", "url",
];
/// Koordynator wątku domyślnie.
pub const KOORDYNATOR: &str = "jarvo";
/// Powyżej tylu adresatów aplikacja pyta o potwierdzenie (ostrzeżenie `wielu:<n>`).
pub const WIELU: usize = 3;

/// Postać do porównań: NFKD bez znaków łączących, ł→l, małe litery („Łowca” → „lowca”, „Wideograf” → „wideograf”).
pub fn zloz(s: &str) -> String {
    let bez_znakow: String = s.nfkd().filter(|c| !is_combining_mark(*c)).collect();
    bez_znakow.replace('ł', "l").replace('Ł', "L").to_lowercase()
}

/// `str.isspace()` z Pythona: Unicode White_Space plus separatory U+001C do U+001F.
pub fn czy_spacja(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn znak_slowa(c: char) -> bool {
    c == '_' || c == '-' || c.is_alphanumeric()
}

/// `_SLOWO.fullmatch(s)`: same znaki słowa albo `-`, co najmniej jeden.
fn slowo_pelne(s: &str) -> bool {
    !s.is_empty() && s.chars().all(znak_slowa)
}

/// Wynik parsowania jednej wiadomości (w Pythonie dataclass `Wynik`, zamrożony).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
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

/// Agent (mapa z Pythona) dla `aliasy_agenta` i `mapa_aliasow`: pola sprowadzone do napisów jak w Pythonie.
pub trait Agent {
    /// Błąd pobrania pola (w wiązaniu `PyErr`).
    type Blad;

    /// `list(agent.get("aliasy") or [])` z elementami `str(x or "")`.
    fn aliasy_surowe(&self) -> Result<Vec<String>, Self::Blad>;

    /// `str(agent.get("handle") or "")`.
    fn uchwyt(&self) -> Result<String, Self::Blad>;

    /// `str(agent.get("name") or "")`.
    fn nazwa_pola(&self) -> Result<String, Self::Blad>;

    /// `str(agent["name"])`.
    fn nazwa_profilu(&self) -> Result<String, Self::Blad>;
}

/// Mapa aliasów: `aliasy.get(klucz)` z Pythona; wartość fałszywa jak brak.
pub trait Aliasy {
    /// Błąd pobrania wartości (w wiązaniu `PyErr`).
    type Blad;

    /// `aliasy.get(klucz)` jako napis, `None` dla braku albo wartości fałszywej.
    fn pobierz(&self, klucz: &str) -> Result<Option<String>, Self::Blad>;
}

/// Mapa nazw wyświetlanych agentów: `if nazwy and nazwy.get(agent): return nazwy[agent]`.
pub trait Nazwy {
    /// Błąd pobrania wartości (w wiązaniu `PyErr`).
    type Blad;

    /// `bool(nazwy)`.
    fn prawdziwe(&self) -> Result<bool, Self::Blad>;

    /// `bool(nazwy.get(agent))`.
    fn czy_ma(&self, agent: &str) -> Result<bool, Self::Blad>;

    /// `nazwy[agent]` jako napis.
    fn element(&self, agent: &str) -> Result<String, Self::Blad>;
}

/// Złożone aliasy jednego agenta: pole `aliasy` (fleet.json z hqbuild), inaczej uchwyt i nazwa profilu.
pub fn aliasy_agenta<A: Agent>(agent: &A) -> Result<Vec<String>, A::Blad> {
    let mut surowe = agent.aliasy_surowe()?;
    if surowe.is_empty() {
        surowe = vec![agent.uchwyt()?, agent.nazwa_pola()?];
    }
    let mut wynik: Vec<String> = Vec::new();
    for x in surowe {
        let a = zloz(&x);
        if slowo_pelne(&a) && !wynik.contains(&a) {
            wynik.push(a);
        }
    }
    Ok(wynik)
}

/// Dokłada aliasy jednego agenta do mapy (lista par w kolejności): zarezerwowane odpadają, przy powtórce wygrywa
/// pierwszy, a `str(a["name"])` jest liczone dla każdego aliasu spoza zarezerwowanych jak w `dict.setdefault`.
pub fn dodaj_aliasy<A: Agent>(mapa: &mut Vec<(String, String)>, agent: &A) -> Result<(), A::Blad> {
    for alias in aliasy_agenta(agent)? {
        if ZAREZERWOWANE.contains(&alias.as_str()) {
            continue;
        }
        let nazwa = agent.nazwa_profilu()?;
        if !mapa.iter().any(|(klucz, _)| klucz == &alias) {
            mapa.push((alias, nazwa));
        }
    }
    Ok(())
}

/// `{złożony alias: nazwa profilu}` z listy agentów: słowa zarezerwowane nie trafiają do mapy, przy powtórce
/// wygrywa pierwszy agent (walidator nie dopuszcza kolizji we flocie).
pub fn mapa_aliasow<'a, A: Agent + 'a>(
    agenci: impl IntoIterator<Item = &'a A>,
) -> Result<Vec<(String, String)>, A::Blad> {
    let mut mapa = Vec::new();
    for agent in agenci {
        dodaj_aliasy(&mut mapa, agent)?;
    }
    Ok(mapa)
}

fn kapitalizuj(s: &str) -> String {
    let mut znaki = s.chars();
    let Some(pierwszy) = znaki.next() else {
        return String::new();
    };
    let mut wynik: String = pierwszy.to_uppercase().collect();
    let reszta: String = znaki.collect();
    wynik.push_str(&reszta.to_lowercase());
    wynik
}

/// Nazwa wyświetlana agenta: `nazwy[agent]`, gdy mapa jest niepusta i ma prawdziwą wartość, inaczej
/// `agent.removeprefix("jarvo-").capitalize()`.
pub fn nazwa<N: Nazwy>(agent: &str, nazwy: Option<&N>) -> Result<String, N::Blad> {
    if let Some(nazwy) = nazwy {
        if nazwy.prawdziwe()? && nazwy.czy_ma(agent)? {
            return nazwy.element(agent);
        }
    }
    let bez = agent.strip_prefix("jarvo-").unwrap_or(agent);
    Ok(kapitalizuj(bez))
}

fn granica_przed_znaki(znaki: &[char], i: usize) -> bool {
    i == 0 || czy_spacja(znaki[i - 1]) || znaki[i - 1] == ','
}

fn granica_po_znaki(znaki: &[char], j: usize) -> bool {
    j >= znaki.len() || czy_spacja(znaki[j]) || znaki[j] == ',' || znaki[j] == ':'
}

/// `_granica_przed(tekst, i)`: początek, spacja albo przecinek przed pozycją `i` (indeks znaku).
pub fn granica_przed(tekst: &str, i: usize) -> bool {
    let znaki: Vec<char> = tekst.chars().collect();
    granica_przed_znaki(&znaki, i)
}

/// `_granica_po(tekst, j)`: koniec, spacja albo znak z `,:` po pozycji `j` (indeks znaku).
pub fn granica_po(tekst: &str, j: usize) -> bool {
    let znaki: Vec<char> = tekst.chars().collect();
    granica_po_znaki(&znaki, j)
}

/// Dopasowanie `_SLOWO` od pozycji `od` (indeks znaku): (słowo, indeks za słowem) albo None.
fn dopasuj_slowo(znaki: &[char], od: usize) -> Option<(String, usize)> {
    let mut koniec = od;
    while koniec < znaki.len() && znak_slowa(znaki[koniec]) {
        koniec += 1;
    }
    if koniec == od {
        None
    } else {
        Some((znaki[od..koniec].iter().copied().collect(), koniec))
    }
}

fn wzmianki_w_tresci_znaki<A, P>(
    znaki: &[char],
    aliasy: &A,
    pomin: P,
) -> Result<(String, Vec<String>), A::Blad>
where
    A: Aliasy,
    P: Fn(&str) -> Result<bool, A::Blad>,
{
    let mut wyjscie = String::new();
    let mut srodek: Vec<String> = Vec::new();
    let mut i = 0usize;
    loop {
        let k = znaki[i..].iter().position(|&c| c == '@').map(|w| i + w);
        let Some(k) = k else {
            wyjscie.extend(znaki[i..].iter().copied());
            break;
        };
        let Some((w, koniec)) = dopasuj_slowo(znaki, k + 1) else {
            wyjscie.extend(znaki[i..=k].iter().copied());
            i = k + 1;
            continue;
        };
        if !granica_przed_znaki(znaki, k) || !granica_po_znaki(znaki, koniec) {
            wyjscie.extend(znaki[i..=k].iter().copied());
            i = k + 1;
            continue;
        }
        let agent = aliasy.pobierz(&zloz(&w))?;
        let mut j = koniec;
        wyjscie.extend(znaki[i..j].iter().copied());
        if let Some(agent) = agent {
            if !pomin(&agent)? && !srodek.contains(&agent) {
                srodek.push(agent.clone());
            }
            if j < znaki.len() && znaki[j] == ':' && j + 1 < znaki.len() && !czy_spacja(znaki[j + 1]) {
                wyjscie.push_str(": ");
                j += 1;
            }
        }
        i = j;
    }
    Ok((wyjscie, srodek))
}

/// Treść z `@alias:x` → `@alias: x` (znane aliasy) i lista agentów wspomnianych w środku (`srodek:`).
pub fn wzmianki_w_tresci<A, P>(tresc: &str, aliasy: &A, pomin: P) -> Result<(String, Vec<String>), A::Blad>
where
    A: Aliasy,
    P: Fn(&str) -> Result<bool, A::Blad>,
{
    let znaki: Vec<char> = tresc.chars().collect();
    wzmianki_w_tresci_znaki(&znaki, aliasy, pomin)
}

/// Adresaci i treść jednej wiadomości. Bezstanowe: brak wiodących wzmianek = koordynator wątku.
pub fn parsuj<A, N>(
    tekst: &str,
    aliasy: &A,
    koordynator: &str,
    nazwy: Option<&N>,
) -> Result<Wynik, A::Blad>
where
    A: Aliasy,
    N: Nazwy<Blad = A::Blad>,
{
    let znaki: Vec<char> = tekst.chars().collect();
    let n = znaki.len();
    let mut i = 0usize;
    while i < n && czy_spacja(znaki[i]) {
        i += 1;
    }
    let mut agenci: Vec<String> = Vec::new();
    let mut ostrzezenia: Vec<String> = Vec::new();
    let mut reszta_od = 0usize;
    while i < n && znaki[i] == '@' && granica_przed_znaki(&znaki, i) {
        let Some((w, koniec)) = dopasuj_slowo(&znaki, i + 1) else {
            break;
        };
        if !granica_po_znaki(&znaki, koniec) {
            break;
        }
        let klucz = zloz(&w);
        if ZAREZERWOWANE.contains(&klucz.as_str()) {
            ostrzezenia.push(format!("zarezerwowane:{w}"));
            break;
        }
        let Some(agent) = aliasy.pobierz(&klucz)? else {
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
        while j < n && (znaki[j] == ',' || czy_spacja(znaki[j])) {
            j += 1;
        }
        i = j;
        reszta_od = j;
    }
    let wiodace = !agenci.is_empty();
    let tresc_raw: String = if wiodace {
        znaki[reszta_od..].iter().copied().collect()
    } else {
        tekst.to_owned()
    };
    let tresc = tresc_raw.trim_matches(czy_spacja).to_owned();
    let mut adresaci: Vec<String> = if wiodace {
        agenci
    } else {
        vec![koordynator.to_owned()]
    };
    let tresc_znaki: Vec<char> = tresc.chars().collect();
    let (tresc, srodek) = wzmianki_w_tresci_znaki(&tresc_znaki, aliasy, |agent: &str| {
        Ok::<bool, A::Blad>(adresaci.iter().any(|a| a == agent))
    })?;
    let mut tresc = tresc.trim_matches(czy_spacja).to_owned();
    if tresc.is_empty() {
        ostrzezenia.push("pusta_tresc".to_owned());
    }
    if adresaci.iter().any(|a| a.as_str() == koordynator) && adresaci.len() > 1 {
        let inni: Vec<String> = adresaci
            .iter()
            .filter(|a| a.as_str() != koordynator)
            .cloned()
            .collect();
        adresaci = vec![koordynator.to_owned()];
        if !tresc.is_empty() {
            let mut nazwy_inni = Vec::with_capacity(inni.len());
            for a in &inni {
                nazwy_inni.push(nazwa(a, nazwy)?);
            }
            tresc.push_str("\n\n(Właściciel chce w tym udziału: ");
            tresc.push_str(&nazwy_inni.join(", "));
            tresc.push_str(".)");
        }
        ostrzezenia.push(format!("koordynuje:{}", inni.join(",")));
    }
    for a in srodek {
        if !adresaci.contains(&a) {
            ostrzezenia.push(format!("srodek:{a}"));
        }
    }
    if adresaci.len() > WIELU {
        ostrzezenia.push(format!("wielu:{}", adresaci.len()));
    }
    let bezposrednio: Vec<String> = adresaci
        .iter()
        .filter(|a| a.as_str() != koordynator)
        .cloned()
        .collect();
    Ok(Wynik {
        adresaci,
        bezposrednio,
        tresc,
        wiodace,
        ostrzezenia,
    })
}

#[cfg(test)]
mod testy {
    use super::*;

    struct AgentTest {
        aliasy: Option<Vec<String>>,
        handle: String,
        name: String,
    }

    impl Agent for AgentTest {
        type Blad = ();

        fn aliasy_surowe(&self) -> Result<Vec<String>, ()> {
            Ok(self.aliasy.clone().unwrap_or_default())
        }

        fn uchwyt(&self) -> Result<String, ()> {
            Ok(self.handle.clone())
        }

        fn nazwa_pola(&self) -> Result<String, ()> {
            Ok(self.name.clone())
        }

        fn nazwa_profilu(&self) -> Result<String, ()> {
            Ok(self.name.clone())
        }
    }

    fn agent(name: &str, handle: &str, aliasy: Option<&[&str]>) -> AgentTest {
        AgentTest {
            aliasy: aliasy.map(|a| a.iter().map(|s| (*s).to_owned()).collect()),
            handle: handle.to_owned(),
            name: name.to_owned(),
        }
    }

    fn agenci_floty() -> Vec<AgentTest> {
        vec![
            agent("jarvo", "jarvo", Some(&["jarvo"])),
            agent("jarvo-sherlock", "sherlock", Some(&["sherlock", "jarvo-sherlock"])),
            agent("jarvo-web", "web", Some(&["web", "jarvo-web"])),
            agent("jarvo-studio", "studio", Some(&["studio", "jarvo-studio"])),
            agent("jarvo-wideo", "wideo", Some(&["wideo", "jarvo-wideo", "wideograf"])),
            agent("jarvo-ads", "ads", Some(&["ads", "jarvo-ads"])),
            agent("jarvo-lowca", "lowca", Some(&["lowca", "jarvo-lowca"])),
            agent("jarvo-mobile", "mobile", Some(&["mobile", "jarvo-mobile", "aplikacje"])),
        ]
    }

    struct AliasyTest(Vec<(String, String)>);

    impl Aliasy for AliasyTest {
        type Blad = ();

        fn pobierz(&self, klucz: &str) -> Result<Option<String>, ()> {
            Ok(self
                .0
                .iter()
                .find(|(k, _)| k == klucz)
                .and_then(|(_, v)| if v.is_empty() { None } else { Some(v.clone()) }))
        }
    }

    struct NazwyTest(Vec<(String, String)>);

    impl Nazwy for NazwyTest {
        type Blad = ();

        fn prawdziwe(&self) -> Result<bool, ()> {
            Ok(!self.0.is_empty())
        }

        fn czy_ma(&self, agent: &str) -> Result<bool, ()> {
            Ok(self.0.iter().any(|(k, v)| k == agent && !v.is_empty()))
        }

        fn element(&self, agent: &str) -> Result<String, ()> {
            self.0
                .iter()
                .find(|(k, _)| k == agent)
                .map(|(_, v)| v.clone())
                .ok_or(())
        }
    }

    fn nazwy(pary: &[(&str, &str)]) -> NazwyTest {
        NazwyTest(
            pary.iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
        )
    }

    fn mapa_floty() -> AliasyTest {
        let agenci = agenci_floty();
        AliasyTest(mapa_aliasow(&agenci).unwrap())
    }

    fn nazwy_floty() -> NazwyTest {
        nazwy(&[
            ("jarvo", "Jarvo"),
            ("jarvo-sherlock", "Sherlock"),
            ("jarvo-web", "Web"),
            ("jarvo-studio", "Studio"),
            ("jarvo-wideo", "Wideograf"),
            ("jarvo-ads", "Ads"),
            ("jarvo-lowca", "Łowca"),
            ("jarvo-mobile", "Aplikacje"),
        ])
    }

    fn wynik(
        adresaci: &[&str],
        bezposrednio: &[&str],
        tresc: &str,
        wiodace: bool,
        ostrzezenia: &[&str],
    ) -> Wynik {
        Wynik {
            adresaci: adresaci.iter().map(|s| (*s).to_owned()).collect(),
            bezposrednio: bezposrednio.iter().map(|s| (*s).to_owned()).collect(),
            tresc: tresc.to_owned(),
            wiodace,
            ostrzezenia: ostrzezenia.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[test]
    fn stale_modulu_jak_w_pythonie() {
        assert_eq!(ZNAK_UCHWYTU, r"[\w-]");
        assert_eq!(WZOR_UCHWYTU, r"^[a-z][a-z0-9]{1,15}$");
        assert_eq!(WZOR_SLOWA, r"[\w-]+");
        assert_eq!(KOORDYNATOR, "jarvo");
        assert_eq!(WIELU, 3);
        assert_eq!(
            ZAREZERWOWANE.to_vec(),
            vec![
                "all", "everyone", "wszyscy", "here", "diff", "staged", "file", "folder", "git", "url"
            ]
        );
    }

    #[test]
    fn zloz_jak_w_pytest() {
        assert_eq!(zloz("ŁÓDŹ Gęś Żółw"), "lodz ges zolw");
        for (wejscie, oczekiwane) in [
            ("Łowca", "lowca"),
            ("Gęś", "ges"),
            ("ŻÓŁW", "zolw"),
            ("Wideograf", "wideograf"),
            ("ﬁ", "fi"),
            ("café", "cafe"),
            ("", ""),
            ("İ", "i"),
            ("Straße", "straße"),
            ("ǳeta", "dzeta"),
        ] {
            assert_eq!(zloz(wejscie), oczekiwane, "{wejscie}");
        }
    }

    #[test]
    fn aliasy_agenta_jak_w_pytest() {
        assert_eq!(
            aliasy_agenta(&agent("a", "", Some(&["all", "Ala"]))).unwrap(),
            vec!["all", "ala"]
        );
        assert_eq!(
            aliasy_agenta(&agent("b", "", Some(&["ala", "bob"]))).unwrap(),
            vec!["ala", "bob"]
        );
        assert_eq!(
            aliasy_agenta(&agent("c", "cecylia", None)).unwrap(),
            vec!["cecylia", "c"]
        );
        assert_eq!(
            aliasy_agenta(&agent("d", "", Some(&["Zły Uchwyt", "Łowca", "", "--"]))).unwrap(),
            vec!["lowca", "--"]
        );
        assert_eq!(
            aliasy_agenta(&agent("N", "H", Some(&[]))).unwrap(),
            vec!["h", "n"]
        );
        assert_eq!(
            aliasy_agenta(&agent("", "", None)).unwrap(),
            Vec::<String>::new()
        );
        assert_eq!(
            aliasy_agenta(&agent("g", "", Some(&["a", "A", "á", "b"]))).unwrap(),
            vec!["a", "b"]
        );
    }

    #[test]
    fn mapa_aliasow_jak_w_pytest() {
        let agenci = vec![
            agent("a", "", Some(&["all", "Ala"])),
            agent("b", "", Some(&["ala", "bob"])),
            agent("c", "cecylia", None),
        ];
        let mapa = mapa_aliasow(&agenci).unwrap();
        assert_eq!(
            mapa,
            vec![
                ("ala".to_owned(), "a".to_owned()),
                ("bob".to_owned(), "b".to_owned()),
                ("cecylia".to_owned(), "c".to_owned()),
                ("c".to_owned(), "c".to_owned()),
            ]
        );
        let flota = agenci_floty();
        let mapa = mapa_aliasow(&flota).unwrap();
        assert!(mapa.contains(&("wideograf".to_owned(), "jarvo-wideo".to_owned())));
        assert!(mapa.contains(&("lowca".to_owned(), "jarvo-lowca".to_owned())));
        assert!(mapa.contains(&("aplikacje".to_owned(), "jarvo-mobile".to_owned())));
        assert!(!mapa.iter().any(|(alias, _)| alias == "all"));
    }

    #[test]
    fn parsuj_jak_w_wektorach_pytest() {
        let mapa = mapa_floty();
        let nazwy = nazwy_floty();
        let puste = NazwyTest(Vec::new());
        let p = |tekst: &str| parsuj(tekst, &mapa, KOORDYNATOR, Some(&nazwy)).unwrap();
        let p_bez = |tekst: &str| parsuj(tekst, &mapa, KOORDYNATOR, Some(&puste)).unwrap();

        assert_eq!(
            p_bez("Zrób stronę"),
            wynik(&["jarvo"], &[], "Zrób stronę", false, &[])
        );
        assert_eq!(
            p_bez("@web popraw stopkę"),
            wynik(&["jarvo-web"], &["jarvo-web"], "popraw stopkę", true, &[])
        );
        assert_eq!(
            p_bez("@Web, @studio: zróbcie baner"),
            wynik(
                &["jarvo-web", "jarvo-studio"],
                &["jarvo-web", "jarvo-studio"],
                "zróbcie baner",
                true,
                &[]
            )
        );
        assert_eq!(
            p_bez("@łowca znajdź 10 firm"),
            wynik(
                &["jarvo-lowca"],
                &["jarvo-lowca"],
                "znajdź 10 firm",
                true,
                &[]
            )
        );
        assert_eq!(
            p_bez("@lowca @Łowca sprawdź"),
            wynik(&["jarvo-lowca"], &["jarvo-lowca"], "sprawdź", true, &[])
        );
        assert_eq!(
            p_bez("Napisz do jan@web.pl"),
            wynik(&["jarvo"], &[], "Napisz do jan@web.pl", false, &[])
        );
        assert_eq!(
            p_bez("Zapytaj @web o stopkę"),
            wynik(
                &["jarvo"],
                &[],
                "Zapytaj @web o stopkę",
                false,
                &["srodek:jarvo-web"]
            )
        );
        assert_eq!(
            p_bez("@file:src/a.py co tu jest"),
            wynik(
                &["jarvo"],
                &[],
                "@file:src/a.py co tu jest",
                false,
                &["zarezerwowane:file"]
            )
        );
        assert_eq!(
            p_bez("@nieznany zrób"),
            wynik(
                &["jarvo"],
                &[],
                "@nieznany zrób",
                false,
                &["nieznany:nieznany"]
            )
        );
        assert_eq!(
            p_bez("@web"),
            wynik(
                &["jarvo-web"],
                &["jarvo-web"],
                "",
                true,
                &["pusta_tresc"]
            )
        );
        assert_eq!(
            p_bez("   @web   zrób"),
            wynik(&["jarvo-web"], &["jarvo-web"], "zrób", true, &[])
        );
        assert_eq!(
            p_bez("@jarvo-web zrób"),
            wynik(&["jarvo-web"], &["jarvo-web"], "zrób", true, &[])
        );
        assert_eq!(
            p_bez("@wideograf zmontuj"),
            wynik(
                &["jarvo-wideo"],
                &["jarvo-wideo"],
                "zmontuj",
                true,
                &[]
            )
        );
        assert_eq!(
            p_bez("@aplikacje zbuduj"),
            wynik(
                &["jarvo-mobile"],
                &["jarvo-mobile"],
                "zbuduj",
                true,
                &[]
            )
        );
        assert_eq!(
            p_bez("@web:popraw"),
            wynik(&["jarvo-web"], &["jarvo-web"], "popraw", true, &[])
        );
        assert_eq!(
            p_bez("@jarvo zaplanuj"),
            wynik(&["jarvo"], &[], "zaplanuj", true, &[])
        );
        assert_eq!(
            p("@jarvo @web zróbcie"),
            wynik(
                &["jarvo"],
                &[],
                "zróbcie\n\n(Właściciel chce w tym udziału: Web.)",
                true,
                &["koordynuje:jarvo-web"]
            )
        );
        assert_eq!(
            p_bez("@all zrób"),
            wynik(
                &["jarvo"],
                &[],
                "@all zrób",
                false,
                &["zarezerwowane:all"]
            )
        );
        assert_eq!(
            p_bez("@web\nzrób to"),
            wynik(&["jarvo-web"], &["jarvo-web"], "zrób to", true, &[])
        );
        assert_eq!(
            p_bez("@WEB zrób"),
            wynik(&["jarvo-web"], &["jarvo-web"], "zrób", true, &[])
        );
        assert_eq!(
            p_bez("@web,zrób"),
            wynik(&["jarvo-web"], &["jarvo-web"], "zrób", true, &[])
        );
        assert_eq!(
            p_bez("(@web) zrób"),
            wynik(&["jarvo"], &[], "(@web) zrób", false, &[])
        );
        assert_eq!(
            p_bez("@web @nieznany zrób"),
            wynik(
                &["jarvo-web"],
                &["jarvo-web"],
                "@nieznany zrób",
                true,
                &["nieznany:nieznany"]
            )
        );
        assert_eq!(
            p_bez("@web.pl jest fajne"),
            wynik(&["jarvo"], &[], "@web.pl jest fajne", false, &[])
        );
        assert_eq!(
            p_bez("@web sprawdź @studio:baner"),
            wynik(
                &["jarvo-web"],
                &["jarvo-web"],
                "sprawdź @studio: baner",
                true,
                &["srodek:jarvo-studio"]
            )
        );
        assert_eq!(
            p_bez("＠web zrób"),
            wynik(&["jarvo"], &[], "＠web zrób", false, &[])
        );
        assert_eq!(
            p_bez("@web @studio @ads @lowca zróbcie"),
            wynik(
                &["jarvo-web", "jarvo-studio", "jarvo-ads", "jarvo-lowca"],
                &["jarvo-web", "jarvo-studio", "jarvo-ads", "jarvo-lowca"],
                "zróbcie",
                true,
                &["wielu:4"]
            )
        );
        assert_eq!(
            p_bez("@jarvo"),
            wynik(&["jarvo"], &[], "", true, &["pusta_tresc"])
        );
        assert_eq!(
            p_bez("@web popraw, @web:sprawdź"),
            wynik(
                &["jarvo-web"],
                &["jarvo-web"],
                "popraw, @web: sprawdź",
                true,
                &[]
            )
        );
        assert_eq!(
            p_bez("@file:x @web zrób"),
            wynik(
                &["jarvo"],
                &[],
                "@file:x @web zrób",
                false,
                &["zarezerwowane:file", "srodek:jarvo-web"]
            )
        );

        // W2: parser bez stanu, po @web następna wiadomość bez @ idzie do koordynatora.
        assert_eq!(
            p_bez("@web popraw"),
            wynik(&["jarvo-web"], &["jarvo-web"], "popraw", true, &[])
        );
        assert_eq!(
            p_bez("zrób"),
            wynik(&["jarvo"], &[], "zrób", false, &[])
        );
        assert_eq!(
            p_bez("@studio zrób"),
            wynik(&["jarvo-studio"], &["jarvo-studio"], "zrób", true, &[])
        );

        // Wektor 32: agent właściciela z agenci.json dochodzi do mapy aliasów.
        let mut agenci = agenci_floty();
        agenci.push(agent("wlasny-nowyagent", "nowyagent", None));
        let mapa2 = AliasyTest(mapa_aliasow(&agenci).unwrap());
        assert_eq!(
            parsuj("@nowyagent zrób", &mapa2, KOORDYNATOR, Some(&puste)).unwrap(),
            wynik(
                &["wlasny-nowyagent"],
                &["wlasny-nowyagent"],
                "zrób",
                true,
                &[]
            )
        );

        // Wektor 33: koordynator wątku testowego E2E.
        let mut agenci = agenci_floty();
        agenci.push(agent("test-e2e-a", "teste2ea", None));
        agenci.push(agent("test-e2e-j", "teste2ej", None));
        let mapa_e2e = AliasyTest(mapa_aliasow(&agenci).unwrap());
        let nazwy_e2e = nazwy(&[
            ("jarvo", "Jarvo"),
            ("test-e2e-a", "Test A"),
            ("test-e2e-j", "Test J"),
        ]);
        assert_eq!(
            parsuj("@teste2ea ala", &mapa_e2e, "test-e2e-j", Some(&nazwy_e2e)).unwrap(),
            wynik(&["test-e2e-a"], &["test-e2e-a"], "ala", true, &[])
        );
        assert_eq!(
            parsuj("dalej", &mapa_e2e, "test-e2e-j", Some(&nazwy_e2e)).unwrap(),
            wynik(&["test-e2e-j"], &[], "dalej", false, &[])
        );
        assert_eq!(
            parsuj(
                "@teste2ej @teste2ea razem",
                &mapa_e2e,
                "test-e2e-j",
                Some(&nazwy_e2e)
            )
            .unwrap(),
            wynik(
                &["test-e2e-j"],
                &[],
                "razem\n\n(Właściciel chce w tym udziału: Test A.)",
                true,
                &["koordynuje:test-e2e-a"]
            )
        );
    }

    #[test]
    fn granice_i_nazwa_jak_w_pythonie() {
        assert!(granica_przed("abc", 0));
        assert!(!granica_przed("abc", 1));
        assert!(!granica_przed("abc", 2));
        assert!(granica_przed("a b", 2));
        assert!(granica_przed("a,b", 2));
        assert!(granica_po("abc", 3));
        assert!(!granica_po("abc", 0));
        assert!(granica_po("a b", 1));
        assert!(granica_po("a,b", 1));
        assert!(granica_po("a:b", 1));

        let puste = NazwyTest(Vec::new());
        let mapa = nazwy(&[("jarvo-web", "Web"), ("test-e2e-a", "")]);
        assert_eq!(nazwa("jarvo-web", Some(&puste)).unwrap(), "Web");
        assert_eq!(nazwa("jarvo-web", None::<&NazwyTest>).unwrap(), "Web");
        assert_eq!(nazwa("jarvo-web", Some(&mapa)).unwrap(), "Web");
        assert_eq!(nazwa("test-e2e-a", Some(&mapa)).unwrap(), "Test-e2e-a");
        assert_eq!(nazwa("JARVO-WEB", None::<&NazwyTest>).unwrap(), "Jarvo-web");
        assert_eq!(nazwa("jarvo-", None::<&NazwyTest>).unwrap(), "");
        assert_eq!(nazwa("Łowca", None::<&NazwyTest>).unwrap(), "Łowca");
    }

    #[test]
    fn wzmianki_w_tresci_poprawia_i_ostrzega() {
        let mapa = mapa_floty();
        let (tresc, srodek) =
            wzmianki_w_tresci("sprawdź @studio:baner", &mapa, |agent| {
                Ok::<bool, ()>(agent == "jarvo-web")
            })
            .unwrap();
        assert_eq!(tresc, "sprawdź @studio: baner");
        assert_eq!(srodek, vec!["jarvo-studio"]);

        let (tresc, srodek) = wzmianki_w_tresci("@file:x @web zrób", &mapa, |agent| {
            Ok::<bool, ()>(agent == "jarvo")
        })
        .unwrap();
        assert_eq!(tresc, "@file:x @web zrób");
        assert_eq!(srodek, vec!["jarvo-web"]);

        for (wejscie, oczekiwane, oczekiwany_srodek) in [
            ("jan@web.pl", "jan@web.pl", Vec::new()),
            ("(@web)", "(@web)", Vec::new()),
            ("@web:popraw", "@web: popraw", vec!["jarvo-web"]),
            ("@web: @web", "@web: @web", vec!["jarvo-web"]),
        ] {
            let (tresc, srodek) =
                wzmianki_w_tresci(wejscie, &mapa, |_agent| Ok::<bool, ()>(false)).unwrap();
            assert_eq!(tresc, oczekiwane, "{wejscie}");
            assert_eq!(srodek, oczekiwany_srodek, "{wejscie}");
        }
    }
}
