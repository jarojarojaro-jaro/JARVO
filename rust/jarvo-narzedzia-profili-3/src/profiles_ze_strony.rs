//! Strona firmy → plan aplikacji: treści, dane firmy, sygnały funkcji i funkcje natywne, które dadzą więcej niż strona.
//!
//! Logika bez Pythona, w tym parser HTML (`CzytnikHtml`). Zależności z `mobile_lib` (HTTP, `json_z`, `DZIS`,
//! `zapisz`, `podsumowanie`) przychodzą przez trait `Zaleznosci`: wiązanie PyO3 woła prawdziwy moduł `mobile_lib`
//! leniwie, bez kopiowania jego logiki. Wiązanie z Pythonem: `rust/jarvo-py/src/profiles_ze_strony.rs`.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::sync::LazyLock;

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, wartosc_cyfry};
use jarvo_fundament::system;
use jarvo_fundament::tekst::zloz;

/// Opis modułu i pomoc główna CLI, dokładnie jak w oryginalnym `ze_strony.py`.
pub const OPIS: &str = "Strona firmy → plan aplikacji: treści, dane firmy, sygnały funkcji i funkcje natywne, które dadzą więcej niż strona.

    ze_strony.py analizuj <url> [--strony 12] [--out out/ze-strony/<domena>]

Czyta stronę główną i do `--strony` podstron z menu (ten sam host, robots.txt, pauzy jak w audycie): nazwę, opis,
logo, kolor marki (meta `theme-color`, manifest, CSS), kontakt (telefon, e-mail, adres, godziny z JSON-LD),
media społecznościowe, politykę prywatności, menu strony, formularze i sygnały: rezerwacje, sklep, karta stałego
klienta, menu / cennik z cenami, blog, wydarzenia, dojazd. Z sygnałów robi propozycję funkcji natywnych
(przypomnienia, karta z kodem QR, oferta offline, zadzwoń i nawiguj, Universal Links ze strony…) i ekranów.

Wynik w `--out`:
- `ze-strony.json` (wszystko, z adresem źródła przy każdej informacji);
- `PLAN-ZE-STRONY.md` (dla właściciela i agenta: ekrany, funkcje natywne, ryzyko 4.2, prace dla Weba);
- `aplikacja.yaml` (dla `aplikacja.py nowa`);
- `zgodnosc.yaml` (dla `zgodnosc.py`; powody uprawnień z JARVO-TODO, bo pisze je człowiek albo agent, nie heurystyka);
- `tresci.json` (pozycje oferty z cenami do zasiania ekranów).

Mniej niż 3 funkcje natywne z mocnym sygnałem = ryzyko odrzucenia za „przepakowaną stronę” (Apple 4.2): plan każe
wrócić do `natywna-czy-pwa`. Kod: 0 = OK, 1 = strona nie odpowiada, 3 = robots.txt zabrania.
";

/// Sygnały funkcji: nazwa i wzorzec w tekście albo adresach strony.
pub const SYGNALY: [(&str, &str); 11] = [
    (
        "rezerwacje",
        r"rezerwac|umów (się|wizyt)|umow wizyt|zarezerwuj|booksy|moment\.pl|versum|termin wizyty|book now|zapisy",
    ),
    (
        "sklep",
        r"koszyk|do koszyka|zamów online|sklep internetowy|checkout|dostaw[ay] do domu|płatność online",
    ),
    (
        "zamowienia",
        r"zamów (online|teraz|z dostawą)|pyszne\.pl|wolt\.com|glovo|uber ?eats|na wynos",
    ),
    (
        "lojalnosc",
        r"karta stałego klienta|program lojalnościow|pieczątk|punkty za zakupy|karta podarunkow|bon podarunkowy",
    ),
    ("menu", r"\bmenu\b|karta dań|nasze dania|pizze|desery|cennik|cena|zł\b"),
    ("wydarzenia", r"wydarzeni|warsztat|zajęcia|grafik|harmonogram|kalendarz"),
    ("blog", r"\bblog\b|aktualności|nowości|artykuł"),
    (
        "lokale",
        r"nasze (lokale|salony|sklepy|punkty|cukiernie|restauracje|kawiarnie|piekarnie)|lokalizacj|znajdź (nas|salon|sklep|cukierni)|dojazd|\bmapa\b|sieć (cukierni|sklepów|salonów|restauracji|kawiarni|piekarni)|punkty sprzedaży",
    ),
    (
        "na_zamowienie",
        r"na zamówienie|zamów tort|zamówienia (tortów|okolicznościowe|świąteczne)|tort(y)? weselne|catering",
    ),
    ("konto", r"zaloguj|moje konto|rejestracja|załóż konto"),
    ("newsletter", r"newsletter|zapisz się"),
];

/// Funkcja natywna: sygnały, opis dla właściciela, moduły, uprawnienie z profilu zgodności.
pub type Funkcja = (
    &'static str,
    &'static [&'static str],
    &'static str,
    &'static [&'static str],
    Option<&'static str>,
);

/// Funkcje natywne w kolejności z oryginału.
pub const FUNKCJE: [Funkcja; 9] = [
    (
        "przypomnienia",
        &["rezerwacje", "wydarzenia"],
        "przypomnienie o wizycie / zajęciach dzień wcześniej (powiadomienie lokalne, bez serwera)",
        &["expo-notifications"],
        Some("powiadomienia"),
    ),
    (
        "kalendarz",
        &["rezerwacje", "wydarzenia"],
        "dodanie wizyty albo wydarzenia do kalendarza telefonu",
        &["expo-calendar"],
        Some("kalendarz"),
    ),
    (
        "karta-qr",
        &["lojalnosc"],
        "karta stałego klienta z kodem QR w telefonie (i w Wallet), pieczątki bez papieru",
        &[],
        None,
    ),
    (
        "oferta-offline",
        &["menu", "sklep"],
        "oferta / menu / cennik dostępne bez internetu (pamięć urządzenia)",
        &[],
        None,
    ),
    (
        "powiadomienia-promocje",
        &["sklep", "zamowienia", "newsletter", "blog"],
        "powiadomienia o nowościach i promocjach (za zgodą, z ustawieniem w aplikacji)",
        &["expo-notifications"],
        Some("powiadomienia"),
    ),
    (
        "zadzwon-nawiguj",
        &["lokale"],
        "„Zadzwoń” i „Nawiguj” jednym dotknięciem, najbliższy lokal",
        &[],
        None,
    ),
    (
        "ponow-zamowienie",
        &["zamowienia", "sklep"],
        "„Zamów jeszcze raz” ostatnie zamówienie (wymaga backendu zamówień)",
        &[],
        None,
    ),
    (
        "zamowienie-ze-zdjeciem",
        &["na_zamowienie"],
        "zamówienie na wydarzenie (tort, catering): data odbioru, zdjęcie inspiracji z galerii, przypomnienie o odbiorze",
        &["expo-image-picker", "expo-notifications"],
        Some("zdjecia"),
    ),
    (
        "linki-ze-strony",
        &[],
        "linki ze strony otwierają aplikację (Universal Links / App Links; pliki .well-known od Weba)",
        &[],
        None,
    ),
];

/// Sygnały, które mogą uzasadniać mocną funkcję natywną.
pub const GLOWNE_SYGNALY: [&str; 7] = [
    "rezerwacje",
    "sklep",
    "zamowienia",
    "lojalnosc",
    "wydarzenia",
    "na_zamowienie",
    "lokale",
];

/// Progi mocnego sygnału, gdy pojedyncze słowo bywa w stopce albo na jednej podstronie.
pub const PROG_MOCNY: [(&str, i64); 3] = [("wydarzenia", 3), ("zamowienia", 2), ("sklep", 2)];

/// Domyślne kolory frameworków i CMS-ów: nie są kolorem marki.
pub const DOMYSLNE_KOLORY: [&str; 36] = [
    "#337AB7", "#286090", "#23527C", "#5BC0DE", "#5CB85C", "#F0AD4E", "#D9534F", "#31B0D5", "#2E6DA4", "#007BFF",
    "#0D6EFD", "#6C757D", "#28A745", "#198754", "#DC3545", "#FFC107", "#17A2B8", "#0DCAF0", "#6610F2", "#6F42C1",
    "#E83E8C", "#D63384", "#FD7E14", "#20C997", "#0073AA", "#2271B1", "#135E96", "#0000EE", "#551A8B", "#3498DB",
    "#2196F3", "#4CAF50", "#F44336", "#FF5722", "#9C27B0", "#3F51B5",
];

pub const WZOR_WEZWANIA: &str =
    r"^(zobacz|sprawdź|sprawdz|zapraszamy|zamów teraz|kliknij|dowiedz się więcej|czytaj więcej)\W*$";
pub const WZOR_STREFA_MENU: &str = r"(^|[\s_-])(menu|nav|navbar|navigation|sidenav|nawigacja)([\s_-]|$)";
pub const WZOR_TELEFON: &str =
    r"(?<![\d+])(?:\+48[\s-]?)?(?:\(?\d{2}\)?[\s-]?\d{3}[\s-]?\d{2}[\s-]?\d{2}|\d{3}[\s-]\d{3}[\s-]\d{3})(?!\d)";
const WZOR_TELEFON_RDZEN: &str =
    r"(?:\+48[\s-]?)?(?:\(?\d{2}\)?[\s-]?\d{3}[\s-]?\d{2}[\s-]?\d{2}|\d{3}[\s-]\d{3}[\s-]\d{3})";
pub const WZOR_EMAIL: &str = r"[\w.+-]+@[\w-]+(?:\.[\w-]+)*\.[a-z]{2,}";
pub const WZOR_OZDOBNIKI: &str = r"[\U0001F000-\U0001FAFF\u2190-\u21FF\u2600-\u27BF\u2B00-\u2BFF\uFE0F\u200d]+";
const WZOR_OZDOBNIKI_RDZEN: &str =
    r"[\x{1F000}-\x{1FAFF}\x{2190}-\x{21FF}\x{2600}-\x{27BF}\x{2B00}-\x{2BFF}\x{FE0F}\x{200D}]+";
pub const WZOR_POMIN_LINKI: &str = r"\.(pdf|jpe?g|png|gif|svg|webp|zip|docx?|xlsx?|mp4)(\?|$)|mailto:|tel:|javascript:|#$|/wp-admin|/feed|/tag/|/author/";
pub const WZOR_CENA: &str = r"(\d{1,4}(?:[ ,.]\d{2})?)\s?(zł|pln)\b";
pub const WZOR_PRIORYTET_LINKOW: &str = r"kontakt|contact|o-nas|about|oferta|menu|cennik|karta|lokal|salon|sklepy|cukierni|restauracj|punkty|godzin|zamow|zamów|rezerw|umow|umów|uslug|usług|produkt";

const WZOR_KONTAKT_URL: &str = r"kontakt|contact";
const WZOR_PRIVACY: &str = r"prywatno|privacy|rodo";
const WZOR_SOCIAL: &str = r"facebook\.com|instagram\.com|tiktok\.com|youtube\.com|linkedin\.com";
const WZOR_EKRAN: &str = r"kontakt|o nas|polityk|regulamin|blog|kariera|praca|strona główna|^start$|home|^(en|pl|de|ua|uk|ru|cz|english|deutsch|polski|українська)$";
const WZOR_SVG: &str = r"\.svg(\?|$)";
const WZOR_OBRAZ_EMAIL: &str = r"\.(png|jpe?g|svg|webp)$";
const WZOR_HEX: &str = r"#([0-9a-fA-F]{6}|[0-9a-fA-F]{3})\b";
const WZOR_SLUG: &str = r"[^a-z0-9]+";
const WZOR_KOLOR: &str = r"\A#[0-9a-fA-F]{6}\z";

static WEZWANIA_RE: LazyLock<Regex> =
    LazyLock::new(|| RegexBuilder::new(WZOR_WEZWANIA).case_insensitive(true).build().unwrap());
static STREFA_MENU_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_STREFA_MENU)
        .case_insensitive(true)
        .build()
        .unwrap()
});
static TELEFON_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_TELEFON_RDZEN).unwrap());
static EMAIL_RE: LazyLock<Regex> =
    LazyLock::new(|| RegexBuilder::new(WZOR_EMAIL).case_insensitive(true).build().unwrap());
static OZDOBNIKI_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_OZDOBNIKI_RDZEN).unwrap());
static POMIN_LINKI_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_POMIN_LINKI)
        .case_insensitive(true)
        .build()
        .unwrap()
});
static CENA_RE: LazyLock<Regex> =
    LazyLock::new(|| RegexBuilder::new(WZOR_CENA).case_insensitive(true).build().unwrap());
static PRIORYTET_LINKOW_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_PRIORYTET_LINKOW)
        .case_insensitive(true)
        .build()
        .unwrap()
});
static KONTAKT_URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_KONTAKT_URL)
        .case_insensitive(true)
        .build()
        .unwrap()
});
static PRIVACY_RE: LazyLock<Regex> =
    LazyLock::new(|| RegexBuilder::new(WZOR_PRIVACY).case_insensitive(true).build().unwrap());
static SOCIAL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_SOCIAL).unwrap());
static EKRAN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_EKRAN).unwrap());
static SVG_RE: LazyLock<Regex> = LazyLock::new(|| RegexBuilder::new(WZOR_SVG).case_insensitive(true).build().unwrap());
static OBRAZ_EMAIL_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_OBRAZ_EMAIL)
        .case_insensitive(true)
        .build()
        .unwrap()
});
static HEX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_HEX).unwrap());
static SLUG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_SLUG).unwrap());
static KOLOR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_KOLOR).unwrap());
static WZORY_SYGNALOW: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    SYGNALY
        .iter()
        .map(|(nazwa, wzor)| (*nazwa, RegexBuilder::new(wzor).case_insensitive(true).build().unwrap()))
        .collect()
});

/// Odpowiedź `mobile_lib.pobierz` potrzebna logice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Odpowiedz {
    pub kod: i64,
    pub tresc: String,
    pub url: String,
}

/// Błąd zależności: odróżnia ConnectionError i Blokada (łapane w `analizuj`) od reszty wyjątków.
pub trait BladZaleznosci: std::fmt::Display {
    fn polaczenie(tekst: String) -> Self;
    fn z_rdzenia(blad: Blad) -> Self;
    fn czy_polaczenie(&self) -> bool;
    fn czy_blokada(&self) -> bool;
}

/// Zależności z `mobile_lib`, wstrzykiwane przez wiązanie PyO3. Parser HTML jest w rdzeniu.
pub trait Zaleznosci {
    type Blad: BladZaleznosci;

    fn pobierz(&mut self, url: &str, roboty: bool, max_mb: Option<u32>) -> Result<Odpowiedz, Self::Blad>;
    fn json_z(&mut self, url: &str) -> Result<Option<Value>, Self::Blad>;
    fn dzis(&mut self) -> Result<String, Self::Blad>;
    fn zapisz(&mut self, sciezka: &std::path::Path, tresc: &str) -> Result<(), Self::Blad>;
    fn podsumowanie(&mut self) -> Result<String, Self::Blad>;
}

/// Wynik `main` z podziałem na wyjście, błąd argumentów i kody wyjścia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikMain {
    Kod {
        kod: i32,
        wyjscie: Option<String>,
        blad: Option<String>,
    },
    Pomoc(String),
    BladArgumentow(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Tryb {
    #[default]
    Zadne,
    Title,
    JsonLd,
    Style,
    Pomin,
}

/// Stan strony zbierany przez zdarzenia parsera HTML (jak klasa `Strona` w oryginale).
#[derive(Debug, Clone, Default)]
pub struct Strona {
    pub tytul: String,
    pub meta: Vec<(String, String)>,
    pub linki: Vec<(String, String)>,
    pub link_rel: Vec<(String, Vec<String>)>,
    pub jsonld: Vec<String>,
    pub tekst: Vec<String>,
    pub obrazy: Vec<(String, String)>,
    pub formularze: usize,
    pub style: Vec<String>,
    w: Tryb,
    a: Option<(String, String)>,
    nav_licznik: usize,
    strefa: Option<(String, usize)>,
    pub nav: Vec<(String, String)>,
    pub nav_poziom: Vec<usize>,
    listy: usize,
}

fn atrybut<'a>(attrs: &'a [(String, Option<String>)], nazwa: &str) -> &'a str {
    for (klucz, wartosc) in attrs.iter().rev() {
        if klucz.to_lowercase() == nazwa {
            return wartosc.as_deref().unwrap_or("");
        }
    }
    ""
}

impl Strona {
    fn meta_ustaw(&mut self, klucz: String, wartosc: String) {
        if let Some(wpis) = self.meta.iter_mut().find(|(k, _)| k == &klucz) {
            wpis.1 = wartosc;
        } else {
            self.meta.push((klucz, wartosc));
        }
    }

    pub fn meta_get(&self, klucz: &str) -> Option<&str> {
        self.meta.iter().find(|(k, _)| k == klucz).map(|(_, v)| v.as_str())
    }

    fn link_rel_dodaj(&mut self, rel: String, href: String) {
        if let Some(wpis) = self.link_rel.iter_mut().find(|(k, _)| k == &rel) {
            wpis.1.push(href);
        } else {
            self.link_rel.push((rel, vec![href]));
        }
    }

    pub fn link_rel_get(&self, rel: &str) -> Option<&Vec<String>> {
        self.link_rel.iter().find(|(k, _)| k == rel).map(|(_, v)| v)
    }

    pub fn handle_starttag(&mut self, tag: &str, attrs: &[(String, Option<String>)]) {
        if tag == "ul" || tag == "ol" {
            self.listy += 1;
        }
        if let Some((tag_strefy, glebokosc)) = self.strefa.as_mut()
            && tag == tag_strefy.as_str()
        {
            *glebokosc += 1;
        } else if self.strefa.is_none() && matches!(tag, "div" | "ul" | "ol") {
            let kombinacja = format!("{} {}", atrybut(attrs, "class"), atrybut(attrs, "id"));
            if STREFA_MENU_RE.is_match(&kombinacja) {
                self.strefa = Some((tag.to_owned(), 1));
            }
        }
        if tag == "title" {
            self.w = Tryb::Title;
        } else if tag == "meta" {
            let name = atrybut(attrs, "name");
            let property = atrybut(attrs, "property");
            let wybrane = if !name.is_empty() { name } else { property };
            let klucz = wybrane.to_lowercase();
            if !klucz.is_empty() {
                self.meta_ustaw(klucz, atrybut(attrs, "content").to_owned());
            }
        } else if tag == "link" {
            let rel = atrybut(attrs, "rel").to_lowercase();
            for r in system::py_split(&rel) {
                self.link_rel_dodaj(r.to_owned(), atrybut(attrs, "href").to_owned());
            }
        } else if tag == "a" {
            self.a = Some((atrybut(attrs, "href").to_owned(), String::new()));
        } else if tag == "img" {
            let opis = format!(
                "{} {} {}",
                atrybut(attrs, "alt"),
                atrybut(attrs, "class"),
                atrybut(attrs, "id")
            )
            .to_lowercase();
            self.obrazy.push((atrybut(attrs, "src").to_owned(), opis));
        } else if tag == "form" {
            self.formularze += 1;
        } else if tag == "nav" || tag == "header" {
            self.nav_licznik += 1;
        } else if tag == "script" && atrybut(attrs, "type").contains("ld+json") {
            self.w = Tryb::JsonLd;
        } else if tag == "style" {
            self.w = Tryb::Style;
        } else if tag == "script" || tag == "noscript" {
            self.w = Tryb::Pomin;
        }
    }

    pub fn handle_endtag(&mut self, tag: &str) {
        if (tag == "ul" || tag == "ol") && self.listy > 0 {
            self.listy -= 1;
        }
        let mut wyczysc_strefe = false;
        if let Some((tag_strefy, glebokosc)) = self.strefa.as_mut()
            && tag == tag_strefy.as_str()
        {
            if *glebokosc > 0 {
                *glebokosc -= 1;
            }
            if *glebokosc == 0 {
                wyczysc_strefe = true;
            }
        }
        if wyczysc_strefe {
            self.strefa = None;
        }
        if tag == "a" && self.a.is_some() {
            let (href, surowy_tekst) = self.a.take().unwrap_or_default();
            let tekst = system::py_split(&surowy_tekst).collect::<Vec<_>>().join(" ");
            self.linki.push((href.clone(), tekst.clone()));
            if (self.nav_licznik > 0 || self.strefa.is_some())
                && !tekst.is_empty()
                && !self.nav.iter().any(|(h, _)| h == &href)
            {
                self.nav.push((href, tekst));
                self.nav_poziom.push(self.listy);
            }
        } else if (tag == "nav" || tag == "header") && self.nav_licznik > 0 {
            self.nav_licznik -= 1;
        } else if matches!(tag, "title" | "script" | "style" | "noscript") {
            self.w = Tryb::Zadne;
        }
    }

    pub fn handle_data(&mut self, data: &str) {
        match self.w {
            Tryb::Title => self.tytul.push_str(data),
            Tryb::JsonLd => self.jsonld.push(data.to_owned()),
            Tryb::Style => self.style.push(data.to_owned()),
            Tryb::Pomin => {}
            Tryb::Zadne => {
                if let Some((_, tekst)) = self.a.as_mut() {
                    tekst.push_str(data);
                }
                let przyciete = system::py_strip(data);
                if !przyciete.is_empty() {
                    self.tekst.push(przyciete.to_owned());
                }
            }
        }
    }
}

/// Encje nazwane HTML5 używane w stronach i typowych treściach; nieznane zostają bez zmian jak w `html.unescape`.
const ENCJE_HTML: &[(&str, &str)] = &[
    ("amp;", "&"),
    ("amp", "&"),
    ("lt;", "<"),
    ("lt", "<"),
    ("gt;", ">"),
    ("gt", ">"),
    ("quot;", "\""),
    ("quot", "\""),
    ("apos;", "'"),
    ("nbsp;", "\u{a0}"),
    ("nbsp", "\u{a0}"),
    ("copy;", "\u{a9}"),
    ("copy", "\u{a9}"),
    ("reg;", "\u{ae}"),
    ("reg", "\u{ae}"),
    ("trade;", "\u{2122}"),
    ("ndash;", "\u{2013}"),
    ("mdash;", "\u{2014}"),
    ("hellip;", "\u{2026}"),
    ("laquo;", "\u{ab}"),
    ("raquo;", "\u{bb}"),
    ("bdquo;", "\u{201e}"),
    ("ldquo;", "\u{201c}"),
    ("rdquo;", "\u{201d}"),
    ("lsquo;", "\u{2018}"),
    ("rsquo;", "\u{2019}"),
    ("bull;", "\u{2022}"),
    ("middot;", "\u{b7}"),
    ("deg;", "\u{b0}"),
    ("plusmn;", "\u{b1}"),
    ("times;", "\u{d7}"),
    ("divide;", "\u{f7}"),
    ("frac12;", "\u{bd}"),
    ("frac14;", "\u{bc}"),
    ("frac34;", "\u{be}"),
    ("euro;", "\u{20ac}"),
    ("pound;", "\u{a3}"),
    ("yen;", "\u{a5}"),
    ("cent;", "\u{a2}"),
    ("sect;", "\u{a7}"),
    ("para;", "\u{b6}"),
    ("dagger;", "\u{2020}"),
    ("Dagger;", "\u{2021}"),
    ("permil;", "\u{2030}"),
    ("lsaquo;", "\u{2039}"),
    ("rsaquo;", "\u{203a}"),
    ("circ;", "\u{2c6}"),
    ("tilde;", "\u{2dc}"),
    ("ensp;", "\u{2002}"),
    ("emsp;", "\u{2003}"),
    ("thinsp;", "\u{2009}"),
    ("zwnj;", "\u{200c}"),
    ("zwj;", "\u{200d}"),
    ("lrm;", "\u{200e}"),
    ("rlm;", "\u{200f}"),
    ("larr;", "\u{2190}"),
    ("uarr;", "\u{2191}"),
    ("rarr;", "\u{2192}"),
    ("darr;", "\u{2193}"),
    ("harr;", "\u{2194}"),
    ("crarr;", "\u{21b5}"),
    ("lArr;", "\u{21d0}"),
    ("uArr;", "\u{21d1}"),
    ("rArr;", "\u{21d2}"),
    ("dArr;", "\u{21d3}"),
    ("hArr;", "\u{21d4}"),
    ("minus;", "\u{2212}"),
    ("lowast;", "\u{2217}"),
    ("radic;", "\u{221a}"),
    ("infin;", "\u{221e}"),
    ("ne;", "\u{2260}"),
    ("le;", "\u{2264}"),
    ("ge;", "\u{2265}"),
    ("asymp;", "\u{2248}"),
    ("equiv;", "\u{2261}"),
    ("sum;", "\u{2211}"),
    ("prod;", "\u{220f}"),
    ("part;", "\u{2202}"),
    ("int;", "\u{222b}"),
    ("alpha;", "\u{3b1}"),
    ("beta;", "\u{3b2}"),
    ("gamma;", "\u{3b3}"),
    ("delta;", "\u{3b4}"),
    ("pi;", "\u{3c0}"),
    ("sigma;", "\u{3c3}"),
    ("omega;", "\u{3c9}"),
    ("spades;", "\u{2660}"),
    ("clubs;", "\u{2663}"),
    ("hearts;", "\u{2665}"),
    ("diams;", "\u{2666}"),
    ("aacute;", "\u{e1}"),
    ("Aacute;", "\u{c1}"),
    ("eacute;", "\u{e9}"),
    ("Eacute;", "\u{c9}"),
    ("iacute;", "\u{ed}"),
    ("Iacute;", "\u{cd}"),
    ("oacute;", "\u{f3}"),
    ("Oacute;", "\u{d3}"),
    ("uacute;", "\u{fa}"),
    ("Uacute;", "\u{da}"),
    ("yacute;", "\u{fd}"),
    ("Yacute;", "\u{dd}"),
    ("acirc;", "\u{e2}"),
    ("Acirc;", "\u{c2}"),
    ("ecirc;", "\u{ea}"),
    ("Ecirc;", "\u{ca}"),
    ("icirc;", "\u{ee}"),
    ("Icirc;", "\u{ce}"),
    ("ocirc;", "\u{f4}"),
    ("Ocirc;", "\u{d4}"),
    ("ucirc;", "\u{fb}"),
    ("Ucirc;", "\u{db}"),
    ("atilde;", "\u{e3}"),
    ("Atilde;", "\u{c3}"),
    ("ntilde;", "\u{f1}"),
    ("Ntilde;", "\u{d1}"),
    ("auml;", "\u{e4}"),
    ("Auml;", "\u{c4}"),
    ("euml;", "\u{eb}"),
    ("Euml;", "\u{cb}"),
    ("iuml;", "\u{ef}"),
    ("Iuml;", "\u{cf}"),
    ("ouml;", "\u{f6}"),
    ("Ouml;", "\u{d6}"),
    ("uuml;", "\u{fc}"),
    ("Uuml;", "\u{dc}"),
    ("yuml;", "\u{ff}"),
    ("szlig;", "\u{df}"),
    ("ccedil;", "\u{e7}"),
    ("Ccedil;", "\u{c7}"),
    ("aogon;", "\u{105}"),
    ("Aogon;", "\u{104}"),
    ("eogon;", "\u{119}"),
    ("Eogon;", "\u{118}"),
    ("nacute;", "\u{144}"),
    ("Nacute;", "\u{143}"),
    ("sacute;", "\u{15b}"),
    ("Sacute;", "\u{15a}"),
    ("zacute;", "\u{17a}"),
    ("Zacute;", "\u{179}"),
    ("zdot;", "\u{17c}"),
    ("Zdot;", "\u{17b}"),
    ("cacute;", "\u{107}"),
    ("Cacute;", "\u{106}"),
    ("not;", "\u{ac}"),
    ("not", "\u{ac}"),
    ("shy;", "\u{ad}"),
    ("micro;", "\u{b5}"),
    ("sup1;", "\u{b9}"),
    ("sup2;", "\u{b2}"),
    ("sup3;", "\u{b3}"),
    ("ordm;", "\u{ba}"),
    ("ordf;", "\u{aa}"),
    ("iquest;", "\u{bf}"),
    ("iexcl;", "\u{a1}"),
    ("brvbar;", "\u{a6}"),
    ("macr;", "\u{af}"),
    ("check;", "\u{2713}"),
    ("cross;", "\u{2717}"),
];

fn encja_dokladna(nazwa: &str) -> Option<&'static str> {
    ENCJE_HTML.iter().find(|(k, _)| *k == nazwa).map(|(_, v)| *v)
}

fn zastepstwo_encji(nazwa: &str) -> String {
    if let Some(v) = encja_dokladna(nazwa) {
        return v.to_owned();
    }
    let mut najlepsza: Option<(&str, &str)> = None;
    for (k, v) in ENCJE_HTML {
        if k.len() < nazwa.len() && nazwa.starts_with(k) && najlepsza.is_none_or(|(bk, _)| k.len() > bk.len()) {
            najlepsza = Some((k, v));
        }
    }
    match najlepsza {
        Some((k, v)) => format!("{v}{}", &nazwa[k.len()..]),
        None => format!("&{nazwa}"),
    }
}

fn nieprawidlowy_kod(kod: u32) -> bool {
    matches!(kod, 1..=8 | 11 | 14..=31 | 127..=159 | 0xFDD0..=0xFDEF) || (kod & 0xFFFE) == 0xFFFE
}

fn numeryczna_encja(cyfry: &str, szesnastkowo: bool) -> String {
    let mut kod: u64 = 0;
    let mut nadmiar = false;
    for znak in cyfry.chars() {
        let cyfra = if szesnastkowo {
            znak.to_digit(16)
        } else {
            znak.to_digit(10)
        };
        let Some(cyfra) = cyfra else {
            return String::new();
        };
        if !nadmiar {
            let podstawa = if szesnastkowo { 16 } else { 10 };
            kod = kod.saturating_mul(podstawa).saturating_add(u64::from(cyfra));
            if kod > 0x10FFFF {
                nadmiar = true;
            }
        }
    }
    if nadmiar || kod > 0x10FFFF {
        return "\u{fffd}".to_owned();
    }
    let kod = kod as u32;
    match kod {
        0 => return "\u{fffd}".to_owned(),
        13 => return "\r".to_owned(),
        128..=159 => {
            const MAPA: [char; 32] = [
                '\u{20ac}', '\u{81}', '\u{201a}', '\u{192}', '\u{201e}', '\u{2026}', '\u{2020}', '\u{2021}', '\u{2c6}',
                '\u{2030}', '\u{160}', '\u{2039}', '\u{152}', '\u{8d}', '\u{17d}', '\u{8f}', '\u{90}', '\u{2018}',
                '\u{2019}', '\u{201c}', '\u{201d}', '\u{2022}', '\u{2013}', '\u{2014}', '\u{2dc}', '\u{2122}',
                '\u{161}', '\u{203a}', '\u{153}', '\u{9d}', '\u{17e}', '\u{178}',
            ];
            return MAPA[(kod - 128) as usize].to_string();
        }
        _ => {}
    }
    if (0xD800..=0xDFFF).contains(&kod) {
        return "\u{fffd}".to_owned();
    }
    if nieprawidlowy_kod(kod) {
        return String::new();
    }
    char::from_u32(kod)
        .map(|c| c.to_string())
        .unwrap_or_else(|| "\u{fffd}".to_owned())
}

fn unescape(tekst: &str) -> String {
    if !tekst.contains('&') {
        return tekst.to_owned();
    }
    let bajty = tekst.as_bytes();
    let mut wynik = String::with_capacity(tekst.len());
    let mut i = 0usize;
    let n = bajty.len();
    while i < n {
        if bajty[i] != b'&' {
            let start = i;
            i += 1;
            while i < n && bajty[i] != b'&' {
                i += 1;
            }
            wynik.push_str(&tekst[start..i]);
            continue;
        }
        let mut dopasowano = false;
        if i + 1 < n && bajty[i + 1] == b'#' {
            let mut j = i + 2;
            let szesnastkowo = j < n && (bajty[j] == b'x' || bajty[j] == b'X');
            if szesnastkowo {
                j += 1;
            }
            let start_cyfr = j;
            while j < n
                && if szesnastkowo {
                    bajty[j].is_ascii_hexdigit()
                } else {
                    bajty[j].is_ascii_digit()
                }
            {
                j += 1;
            }
            if j > start_cyfr {
                let cyfry = &tekst[start_cyfr..j];
                if j < n && bajty[j] == b';' {
                    j += 1;
                }
                wynik.push_str(&numeryczna_encja(cyfry, szesnastkowo));
                i = j;
                dopasowano = true;
            }
        }
        if dopasowano {
            continue;
        }
        let start_nazwy = i + 1;
        let mut j = start_nazwy;
        let mut liczba = 0usize;
        for (przesuniecie, znak) in tekst[start_nazwy..].char_indices() {
            if liczba >= 32 {
                break;
            }
            if matches!(znak, '\t' | '\n' | '\x0c' | ' ' | '<' | '&' | '#' | ';') {
                break;
            }
            j = start_nazwy + przesuniecie + znak.len_utf8();
            liczba += 1;
        }
        if liczba > 0 {
            if j < n && bajty[j] == b';' {
                j += 1;
            }
            wynik.push_str(&zastepstwo_encji(&tekst[start_nazwy..j]));
            i = j;
            continue;
        }
        wynik.push('&');
        i += 1;
    }
    wynik
}

fn unescape_attr(tekst: &str) -> String {
    if !tekst.contains('&') {
        return tekst.to_owned();
    }
    let bajty = tekst.as_bytes();
    let mut wynik = String::with_capacity(tekst.len());
    let mut i = 0usize;
    let n = bajty.len();
    while i < n {
        if bajty[i] != b'&' {
            let start = i;
            i += 1;
            while i < n && bajty[i] != b'&' {
                i += 1;
            }
            wynik.push_str(&tekst[start..i]);
            continue;
        }
        if i + 1 < n && bajty[i + 1] == b'#' {
            let mut j = i + 2;
            let szesnastkowo = j < n && (bajty[j] == b'x' || bajty[j] == b'X');
            if szesnastkowo {
                j += 1;
            }
            let start_cyfr = j;
            while j < n
                && if szesnastkowo {
                    bajty[j].is_ascii_hexdigit()
                } else {
                    bajty[j].is_ascii_digit()
                }
            {
                j += 1;
            }
            if j > start_cyfr {
                let cyfry = &tekst[start_cyfr..j];
                if j < n && bajty[j] == b';' {
                    j += 1;
                }
                wynik.push_str(&numeryczna_encja(cyfry, szesnastkowo));
                i = j;
                continue;
            }
        }
        if i + 1 < n && bajty[i + 1].is_ascii_alphabetic() {
            let mut j = i + 2;
            while j < n && bajty[j].is_ascii_alphanumeric() {
                j += 1;
            }
            let mut koncowy = 0u8;
            if j < n && (bajty[j] == b';' || bajty[j] == b'=') {
                koncowy = bajty[j];
                j += 1;
            }
            if koncowy != b'='
                && let Some(wartosc) = encja_dokladna(&tekst[i + 1..j])
            {
                wynik.push_str(wartosc);
                i = j;
                continue;
            }
            wynik.push_str(&tekst[i..j]);
            i = j;
            continue;
        }
        wynik.push('&');
        i += 1;
    }
    wynik
}

fn bialy(znak: char) -> bool {
    matches!(znak, '\t' | '\n' | '\r' | '\x0c' | ' ')
}

fn nastepny_znak(tekst: &str, pozycja: usize) -> Option<(char, usize)> {
    tekst
        .get(pozycja..)?
        .chars()
        .next()
        .map(|znak| (znak, pozycja + znak.len_utf8()))
}

struct SkanTag {
    koniec: usize,
    tag: String,
    attrs: Vec<(String, Option<String>)>,
    samozamykajacy: bool,
}

fn skanuj_tag(raw: &str, start: usize) -> Option<SkanTag> {
    let n = raw.len();
    let (pierwszy, mut p) = nastepny_znak(raw, start)?;
    if !pierwszy.is_ascii_alphabetic() {
        return None;
    }
    while let Some((znak, next)) = nastepny_znak(raw, p) {
        if bialy(znak) || matches!(znak, '/' | '>') {
            break;
        }
        p = next;
    }
    let tag = raw[start..p].to_lowercase();
    while let Some((znak, next)) = nastepny_znak(raw, p) {
        if bialy(znak) {
            p = next;
            continue;
        }
        if znak == '/' {
            if raw[next..].starts_with('>') {
                break;
            }
            p = next;
            continue;
        }
        break;
    }
    let mut attrs: Vec<(String, Option<String>)> = Vec::new();
    loop {
        if p >= n {
            break;
        }
        let poprzedni = raw[..p].chars().next_back();
        if !poprzedni.is_some_and(|znak| znak == '"' || znak == '\'' || bialy(znak) || znak == '/') {
            break;
        }
        let (znak, next) = nastepny_znak(raw, p)?;
        if bialy(znak) || matches!(znak, '/' | '>') {
            break;
        }
        let start_atrybutu = p;
        p = next;
        while let Some((znak2, next2)) = nastepny_znak(raw, p) {
            if bialy(znak2) || matches!(znak2, '/' | '=' | '>') {
                break;
            }
            p = next2;
        }
        let nazwa = raw[start_atrybutu..p].to_lowercase();
        let po_nazwie = p;
        while let Some((znak2, next2)) = nastepny_znak(raw, p) {
            if bialy(znak2) {
                p = next2;
            } else {
                break;
            }
        }
        let mut wartosc: Option<String> = None;
        if p < n && raw.as_bytes()[p] == b'=' {
            p += 1;
            while let Some((znak2, next2)) = nastepny_znak(raw, p) {
                if bialy(znak2) {
                    p = next2;
                } else {
                    break;
                }
            }
            let (znak2, next2) = nastepny_znak(raw, p)?;
            if znak2 == '\'' || znak2 == '"' {
                let cytat = znak2;
                p = next2;
                let start_wartosci = p;
                let mut koniec_wartosci = None;
                while let Some((znak3, next3)) = nastepny_znak(raw, p) {
                    if znak3 == cytat {
                        koniec_wartosci = Some(p);
                        p = next3;
                        break;
                    }
                    p = next3;
                }
                let koniec_wartosci = koniec_wartosci?;
                let surowa = &raw[start_wartosci..koniec_wartosci];
                wartosc = Some(if surowa.is_empty() {
                    String::new()
                } else {
                    unescape_attr(surowa)
                });
            } else {
                let start_wartosci = p;
                while let Some((znak3, next3)) = nastepny_znak(raw, p) {
                    if bialy(znak3) || znak3 == '>' {
                        break;
                    }
                    p = next3;
                }
                let surowa = &raw[start_wartosci..p];
                wartosc = Some(if surowa.is_empty() {
                    String::new()
                } else {
                    unescape_attr(surowa)
                });
            }
        } else {
            p = po_nazwie;
        }
        attrs.push((nazwa, wartosc));
        while let Some((znak2, next2)) = nastepny_znak(raw, p) {
            if bialy(znak2) || (znak2 == '/' && !raw[next2..].starts_with('>')) {
                p = next2;
            } else {
                break;
            }
        }
    }
    if p + 1 < n && raw.as_bytes()[p] == b'/' && raw.as_bytes()[p + 1] == b'>' {
        return Some(SkanTag {
            koniec: p + 2,
            tag,
            attrs,
            samozamykajacy: true,
        });
    }
    if p < n && raw.as_bytes()[p] == b'>' {
        return Some(SkanTag {
            koniec: p + 1,
            tag,
            attrs,
            samozamykajacy: false,
        });
    }
    None
}

enum WynikKoncowy {
    Niepelny,
    Pomin { koniec: usize },
    Tag { koniec: usize, tag: String },
}

fn parsuj_endtag(raw: &str, i: usize) -> WynikKoncowy {
    if !raw[i + 2..].contains('>') {
        return WynikKoncowy::Niepelny;
    }
    let Some((znak, _)) = nastepny_znak(raw, i + 2) else {
        return WynikKoncowy::Niepelny;
    };
    if !znak.is_ascii_alphabetic() {
        if znak == '>' {
            return WynikKoncowy::Pomin { koniec: i + 3 };
        }
        let Some(pos) = raw[i + 2..].find('>') else {
            return WynikKoncowy::Niepelny;
        };
        return WynikKoncowy::Pomin {
            koniec: i + 2 + pos + 1,
        };
    }
    match skanuj_tag(raw, i + 2) {
        Some(skan) => WynikKoncowy::Tag {
            koniec: skan.koniec,
            tag: skan.tag,
        },
        None => WynikKoncowy::Niepelny,
    }
}

fn parsuj_komentarz(raw: &str, i: usize) -> Option<usize> {
    let bajty = raw.as_bytes();
    let n = bajty.len();
    let mut p = i + 4;
    while p < n {
        if p + 4 <= n && &bajty[p..p + 4] == b"--!>" {
            return Some(p + 4);
        }
        if p + 3 <= n && &bajty[p..p + 3] == b"-->" {
            return Some(p + 3);
        }
        p += 1;
    }
    if raw.get(i + 4..).is_some_and(|r| r.starts_with("->")) {
        return Some(i + 6);
    }
    if raw.get(i + 4..).is_some_and(|r| r.starts_with('>')) {
        return Some(i + 5);
    }
    None
}

fn parsuj_pi(raw: &str, i: usize) -> Option<usize> {
    raw.get(i + 2..)?.find('>').map(|pos| i + 2 + pos + 1)
}

fn parsuj_deklaracje(raw: &str, i: usize) -> Option<usize> {
    if raw[i..].starts_with("<![CDATA[") {
        return raw.get(i + 9..)?.find("]]>").map(|pos| i + 9 + pos + 3);
    }
    if raw.get(i..i + 9).is_some_and(|r| r.eq_ignore_ascii_case("<!doctype")) {
        return raw.get(i + 9..)?.find('>').map(|pos| i + 9 + pos + 1);
    }
    raw.get(i + 2..)?.find('>').map(|pos| i + 2 + pos + 1)
}

fn znajdz_koniec_cdata(raw: &str, od: usize, element: &str) -> Option<usize> {
    if element == "plaintext" {
        return None;
    }
    let bajty = raw.as_bytes();
    let wzor: Vec<u8> = element.bytes().map(|b| b.to_ascii_lowercase()).collect();
    let n = bajty.len();
    let mut p = od;
    while p + 2 + wzor.len() <= n {
        if bajty[p] == b'<' && bajty[p + 1] == b'/' {
            let pasuje = wzor
                .iter()
                .enumerate()
                .all(|(k, w)| bajty[p + 2 + k].to_ascii_lowercase() == *w);
            if pasuje {
                let po = p + 2 + wzor.len();
                if po < n && matches!(bajty[po], b'\t' | b'\n' | b'\r' | b'\x0c' | b' ' | b'/' | b'>') {
                    return Some(p);
                }
            }
        }
        p += 1;
    }
    None
}

/// Stan parsera HTML (zachowanie parsera Pythona z `convert_charrefs=True`, bez Pythona).
#[derive(Debug, Clone)]
pub struct CzytnikHtml {
    strona: Strona,
    rawdata: String,
    cdata: Option<String>,
    escapable: bool,
}

impl Default for CzytnikHtml {
    fn default() -> Self {
        CzytnikHtml {
            strona: Strona::default(),
            rawdata: String::new(),
            cdata: None,
            escapable: true,
        }
    }
}

impl CzytnikHtml {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ze_strony(strona: Strona) -> Self {
        CzytnikHtml {
            strona,
            ..Self::default()
        }
    }

    pub fn strona(&self) -> &Strona {
        &self.strona
    }

    pub fn strona_mut(&mut self) -> &mut Strona {
        &mut self.strona
    }

    pub fn into_strona(self) -> Strona {
        self.strona
    }

    pub fn feed(&mut self, dane: &str) {
        self.rawdata.push_str(dane);
        self.goahead(false);
    }

    pub fn close(&mut self) {
        self.goahead(true);
    }

    fn goahead(&mut self, koniec: bool) {
        let raw = std::mem::take(&mut self.rawdata);
        let n = raw.len();
        let mut i = 0usize;
        while i < n {
            if self.cdata.is_none() {
                let mut j = raw[i..].find('<').map(|p| i + p);
                if j.is_none() {
                    let mut ampersand = None;
                    for (przesuniecie, znak) in raw[i..].char_indices().rev().take(34) {
                        if znak == '&' {
                            ampersand = Some(i + przesuniecie);
                            break;
                        }
                    }
                    if let Some(p) = ampersand
                        && !raw[p..]
                            .chars()
                            .any(|c| matches!(c, '\t' | '\n' | '\r' | '\x0c' | ' ' | ';'))
                    {
                        break;
                    }
                    j = Some(n);
                }
                let j = j.unwrap_or(n);
                if i < j {
                    let dane = unescape(&raw[i..j]);
                    self.strona.handle_data(&dane);
                }
                i = j;
                if i == n {
                    break;
                }
                let nastepny = raw.as_bytes().get(i + 1).copied();
                let k = if nastepny.is_some_and(|b| b.is_ascii_alphabetic()) {
                    match skanuj_tag(&raw, i + 1) {
                        Some(skan) => {
                            if skan.samozamykajacy {
                                self.strona.handle_starttag(&skan.tag, &skan.attrs);
                                self.strona.handle_endtag(&skan.tag);
                            } else {
                                self.strona.handle_starttag(&skan.tag, &skan.attrs);
                                if matches!(
                                    skan.tag.as_str(),
                                    "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext"
                                ) {
                                    self.cdata = Some(skan.tag);
                                    self.escapable = false;
                                } else if matches!(skan.tag.as_str(), "textarea" | "title") {
                                    self.cdata = Some(skan.tag);
                                    self.escapable = true;
                                }
                            }
                            Some(skan.koniec)
                        }
                        None => None,
                    }
                } else if raw[i..].starts_with("</") {
                    match parsuj_endtag(&raw, i) {
                        WynikKoncowy::Tag { koniec, tag } => {
                            self.strona.handle_endtag(&tag);
                            self.cdata = None;
                            self.escapable = true;
                            Some(koniec)
                        }
                        WynikKoncowy::Pomin { koniec } => Some(koniec),
                        WynikKoncowy::Niepelny => None,
                    }
                } else if raw[i..].starts_with("<!--") {
                    parsuj_komentarz(&raw, i)
                } else if raw[i..].starts_with("<?") {
                    parsuj_pi(&raw, i)
                } else if raw[i..].starts_with("<!") {
                    parsuj_deklaracje(&raw, i)
                } else if i + 1 < n || koniec {
                    self.strona.handle_data("<");
                    Some(i + 1)
                } else {
                    break;
                };
                match k {
                    Some(k) => {
                        i = k;
                        if i == n {
                            break;
                        }
                    }
                    None => {
                        if !koniec {
                            break;
                        }
                        if !nastepny.is_some_and(|b| b.is_ascii_alphabetic())
                            && raw[i..].starts_with("</")
                            && i + 2 == n
                        {
                            self.strona.handle_data("</");
                        }
                        i = n;
                    }
                }
            } else {
                let element = self.cdata.clone().unwrap_or_default();
                let pos = znajdz_koniec_cdata(&raw, i, &element);
                let Some(pos) = pos else {
                    if !koniec {
                        break;
                    }
                    let dane = if self.escapable {
                        unescape(&raw[i..n])
                    } else {
                        raw[i..n].to_owned()
                    };
                    self.strona.handle_data(&dane);
                    i = n;
                    break;
                };
                if i < pos {
                    let surowe = &raw[i..pos];
                    let dane = if self.escapable {
                        unescape(surowe)
                    } else {
                        surowe.to_owned()
                    };
                    self.strona.handle_data(&dane);
                }
                i = pos;
                if i == n {
                    break;
                }
                match parsuj_endtag(&raw, i) {
                    WynikKoncowy::Tag { koniec, tag } => {
                        self.strona.handle_endtag(&tag);
                        self.cdata = None;
                        self.escapable = true;
                        i = koniec;
                    }
                    WynikKoncowy::Pomin { koniec } => {
                        i = koniec;
                    }
                    WynikKoncowy::Niepelny => {
                        if !koniec {
                            break;
                        }
                        i = n;
                    }
                }
            }
        }
        if koniec && i < n {
            let dane = if self.cdata.is_none() || self.escapable {
                unescape(&raw[i..n])
            } else {
                raw[i..n].to_owned()
            };
            self.strona.handle_data(&dane);
            i = n;
        }
        if i < n {
            self.rawdata = raw[i..].to_owned();
        }
    }
}

pub fn parsuj_html(html: &str) -> Strona {
    let mut czytnik = CzytnikHtml::new();
    czytnik.feed(html);
    czytnik.into_strona()
}

fn jsonld(bloki: &[String]) -> Vec<Map<String, Value>> {
    let mut wynik = Vec::new();
    for blok in bloki {
        let Ok(d) = jarvo_fundament::json::loads(blok) else {
            continue;
        };
        match d {
            Value::Array(lista) => {
                for x in lista {
                    if let Value::Object(mapa) = x {
                        wynik.push(mapa);
                    }
                }
            }
            Value::Object(mapa) => {
                if let Some(graph) = mapa.get("@graph") {
                    if let Value::Array(lista) = graph {
                        for x in lista {
                            if let Value::Object(m) = x {
                                wynik.push(m.clone());
                            }
                        }
                    }
                } else {
                    wynik.push(mapa);
                }
            }
            _ => {}
        }
    }
    wynik
}

fn firma_z_jsonld(obiekty: &[Map<String, Value>]) -> Map<String, Value> {
    for o in obiekty {
        let typ = o.get("@type");
        let typy: Vec<&Value> = match typ {
            Some(Value::Array(lista)) => lista.iter().collect(),
            Some(v) => vec![v],
            None => vec![],
        };
        let pasuje = typy.iter().any(|t| {
            if !prawdziwa(t) {
                return false;
            }
            match t {
                Value::String(s) => !matches!(
                    s.as_str(),
                    "WebSite" | "WebPage" | "BreadcrumbList" | "SearchAction" | "ImageObject"
                ),
                _ => true,
            }
        });
        if !pasuje {
            continue;
        }
        let typ_pierwszy = typy.first().map(|t| (*t).clone()).unwrap_or(Value::Null);
        let mut adr = o.get("address").cloned().unwrap_or(Value::Null);
        if !prawdziwa(&adr) {
            adr = Value::Object(Map::new());
        }
        if let Value::Array(lista) = &adr {
            adr = lista.first().cloned().unwrap_or_else(|| Value::Object(Map::new()));
        }
        let godziny = match o.get("openingHours").filter(|v| prawdziwa(v)) {
            Some(v) => v.clone(),
            None => {
                let mut lista = Vec::new();
                if let Some(Value::Array(specs)) = o.get("openingHoursSpecification") {
                    for s in specs {
                        if let Value::Object(sm) = s {
                            let dzien = match sm.get("dayOfWeek") {
                                Some(Value::Array(dni)) => dni.iter().map(tekst_pythona).collect::<Vec<_>>().join(","),
                                Some(v) => tekst_pythona(v),
                                None => String::new(),
                            };
                            let opens = sm.get("opens").map(tekst_pythona).unwrap_or_default();
                            let closes = sm.get("closes").map(tekst_pythona).unwrap_or_default();
                            lista.push(Value::String(format!("{dzien} {opens}–{closes}")));
                        }
                    }
                }
                Value::Array(lista)
            }
        };
        let godziny_val = if godziny.is_array() {
            godziny
        } else {
            Value::Array(vec![godziny])
        };
        let adres = match &adr {
            Value::Object(m) => {
                let mut czesci = Vec::new();
                for klucz in ["streetAddress", "postalCode", "addressLocality"] {
                    if let Some(v) = m.get(klucz)
                        && prawdziwa(v)
                    {
                        czesci.push(tekst_pythona(v));
                    }
                }
                Value::String(czesci.join(", "))
            }
            inne => Value::String(tekst_pythona(inne)),
        };
        let logo = match o.get("logo") {
            Some(Value::Object(m)) => m.get("url").cloned().unwrap_or(Value::Null),
            Some(v) => v.clone(),
            None => Value::Null,
        };
        let mut wynik = Map::new();
        wynik.insert("nazwa".to_owned(), o.get("name").cloned().unwrap_or(Value::Null));
        wynik.insert("typ".to_owned(), typ_pierwszy);
        wynik.insert("telefon".to_owned(), o.get("telephone").cloned().unwrap_or(Value::Null));
        wynik.insert("email".to_owned(), o.get("email").cloned().unwrap_or(Value::Null));
        wynik.insert("adres".to_owned(), adres);
        wynik.insert("godziny".to_owned(), godziny_val);
        wynik.insert("logo".to_owned(), logo);
        return wynik;
    }
    Map::new()
}

fn nasycenie(hex_: &str) -> (f64, f64) {
    let r = u8::from_str_radix(&hex_[1..3], 16).unwrap_or(0) as f64 / 255.0;
    let g = u8::from_str_radix(&hex_[3..5], 16).unwrap_or(0) as f64 / 255.0;
    let b = u8::from_str_radix(&hex_[5..7], 16).unwrap_or(0) as f64 / 255.0;
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    (if mx == 0.0 { 0.0 } else { (mx - mn) / mx }, mx)
}

pub fn dominujacy(tekst: &str) -> Option<String> {
    let mut kolejnosc: Vec<String> = Vec::new();
    let mut liczby: HashMap<String, usize> = HashMap::new();
    for caps in HEX_RE.captures_iter(tekst) {
        let Some(m) = caps.get(1) else {
            continue;
        };
        let hex = m.as_str();
        let pelny = if hex.len() == 6 {
            hex.to_ascii_uppercase()
        } else {
            hex.chars()
                .flat_map(|c| [c, c])
                .collect::<String>()
                .to_ascii_uppercase()
        };
        let k = format!("#{pelny}");
        let (nas, jas) = nasycenie(&k);
        if nas >= 0.35 && (0.25..=0.95).contains(&jas) && !DOMYSLNE_KOLORY.contains(&k.as_str()) {
            if let Some(n) = liczby.get_mut(&k) {
                *n += 1;
            } else {
                liczby.insert(k.clone(), 1);
                kolejnosc.push(k);
            }
        }
    }
    let mut najlepszy: Option<(String, usize)> = None;
    for k in kolejnosc {
        let n = liczby[&k];
        if najlepszy.as_ref().is_none_or(|(_, bn)| n > *bn) {
            najlepszy = Some((k, n));
        }
    }
    najlepszy.map(|(k, _)| k)
}

pub fn kolor_z_css<E: BladZaleznosci>(
    glowna: &Strona,
    baza: &str,
    host: &str,
    zaleznosci: &mut dyn Zaleznosci<Blad = E>,
) -> Result<Option<String>, E> {
    let mut css = glowna.style.join(" ");
    let hrefs: Vec<String> = glowna
        .link_rel_get("stylesheet")
        .map(|v| v.iter().take(2).cloned().collect())
        .unwrap_or_default();
    for href in hrefs {
        let u = urljoin(baza, &href);
        if urlsplit(&u).netloc == host {
            match zaleznosci.pobierz(&u, true, Some(2)) {
                Ok(odp) => {
                    css.push(' ');
                    css.push_str(&odp.tresc);
                }
                Err(e) if e.czy_polaczenie() || e.czy_blokada() => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(dominujacy(&css))
}

pub fn kolor_z_logo<E: BladZaleznosci>(
    logo: Option<&str>,
    zaleznosci: &mut dyn Zaleznosci<Blad = E>,
) -> Result<Option<String>, E> {
    let Some(logo) = logo else {
        return Ok(None);
    };
    if logo.is_empty() || !SVG_RE.is_match(logo) {
        return Ok(None);
    }
    match zaleznosci.pobierz(logo, true, Some(2)) {
        Ok(odp) => Ok(dominujacy(&odp.tresc)),
        Err(e) if e.czy_polaczenie() || e.czy_blokada() => Ok(None),
        Err(e) => Err(e),
    }
}

pub fn czytaj<E: BladZaleznosci>(
    url: &str,
    zaleznosci: &mut dyn Zaleznosci<Blad = E>,
) -> Result<(Strona, Odpowiedz), E> {
    let odp = zaleznosci.pobierz(url, true, None)?;
    if odp.kod >= 400 {
        return Err(E::polaczenie(format!("{url}: HTTP {}", odp.kod)));
    }
    let strona = parsuj_html(&odp.tresc);
    Ok((strona, odp))
}

fn odfiltruj_telefon(tekst: &str) -> String {
    tekst
        .chars()
        .filter(|c| *c == '+' || wartosc_cyfry(*c).is_some())
        .collect()
}

fn liczba_cyfr(tekst: &str) -> usize {
    tekst.chars().filter(|c| wartosc_cyfry(*c).is_some()).count()
}

fn unikaty<T: Clone + Eq + std::hash::Hash>(lista: Vec<T>) -> Vec<T> {
    let mut widziane = HashSet::new();
    let mut wynik = Vec::new();
    for x in lista {
        if widziane.insert(x.clone()) {
            wynik.push(x);
        }
    }
    wynik
}

fn findall_telefon(tekst: &str) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut start = 0usize;
    while start <= tekst.len() {
        let Some(m) = TELEFON_RE.find_at(tekst, start) else {
            break;
        };
        let s = m.start();
        let e = m.end();
        let przed = tekst[..s].chars().next_back();
        let po = tekst[e..].chars().next();
        let zle_przed = przed.is_some_and(|c| c == '+' || wartosc_cyfry(c).is_some());
        let zle_po = po.is_some_and(|c| wartosc_cyfry(c).is_some());
        if !zle_przed && !zle_po {
            wynik.push(m.as_str().to_owned());
            start = e;
        } else {
            let next = tekst[s..].chars().next().map_or(tekst.len(), |c| s + c.len_utf8());
            if next <= start {
                break;
            }
            start = next;
        }
    }
    wynik
}

fn kontakty(s: &Strona) -> (Vec<String>, Vec<String>) {
    let tekst = s.tekst.join(" ");
    let mut tel: Vec<String> = s
        .linki
        .iter()
        .filter(|(h, _)| h.starts_with("tel:"))
        .map(|(h, _)| odfiltruj_telefon(&h[4..]))
        .collect();
    if tel.is_empty() {
        tel = findall_telefon(&tekst)
            .into_iter()
            .map(|t| odfiltruj_telefon(&t))
            .collect();
    }
    let mut mail: Vec<String> = s
        .linki
        .iter()
        .filter(|(h, _)| h.starts_with("mailto:"))
        .map(|(h, _)| unquote(h[7..].split('?').next().unwrap_or("")))
        .collect();
    if mail.is_empty() {
        mail = EMAIL_RE
            .find_iter(&tekst)
            .map(|m| m.as_str().to_owned())
            .filter(|e| !OBRAZ_EMAIL_RE.is_match(e))
            .collect();
    }
    let tel = unikaty(tel).into_iter().filter(|t| liczba_cyfr(t) >= 9).collect();
    (tel, unikaty(mail))
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct UrlCzesci {
    scheme: String,
    netloc: String,
    path: String,
    query: Option<String>,
    fragment: Option<String>,
}

fn urlsplit(url: &str) -> UrlCzesci {
    let mut tekst: String = url.chars().skip_while(|c| u32::from(*c) <= 0x20).collect();
    tekst.retain(|c| !matches!(c, '\t' | '\r' | '\n'));
    let mut scheme = String::new();
    let mut reszta = tekst.as_str();
    if let Some(i) = reszta.find(':')
        && i > 0
    {
        let kandydat = &reszta[..i];
        if kandydat.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
            && kandydat
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        {
            scheme = kandydat.to_ascii_lowercase();
            reszta = &reszta[i + 1..];
        }
    }
    let mut netloc = String::new();
    if let Some(po) = reszta.strip_prefix("//") {
        let koniec = po.find(['/', '?', '#']).unwrap_or(po.len());
        netloc = po[..koniec].to_owned();
        reszta = &po[koniec..];
    }
    let mut fragment = None;
    if let Some((przed, po)) = reszta.split_once('#') {
        fragment = Some(po.to_owned());
        reszta = przed;
    }
    let mut query = None;
    if let Some((przed, po)) = reszta.split_once('?') {
        query = Some(po.to_owned());
        reszta = przed;
    }
    UrlCzesci {
        scheme,
        netloc,
        path: reszta.to_owned(),
        query,
        fragment,
    }
}

fn urlunsplit(
    scheme: Option<&str>,
    netloc: Option<&str>,
    path: &str,
    query: Option<&str>,
    fragment: Option<&str>,
) -> String {
    let mut wynik = String::new();
    if let Some(s) = scheme
        && !s.is_empty()
    {
        wynik.push_str(s);
        wynik.push(':');
    }
    let s = scheme.unwrap_or("");
    let netloc = netloc.unwrap_or("");
    if !netloc.is_empty() || (!s.is_empty() && path.starts_with("//")) {
        wynik.push_str("//");
    }
    wynik.push_str(netloc);
    wynik.push_str(path);
    if let Some(q) = query
        && !q.is_empty()
    {
        wynik.push('?');
        wynik.push_str(q);
    }
    if let Some(f) = fragment
        && !f.is_empty()
    {
        wynik.push('#');
        wynik.push_str(f);
    }
    wynik
}

fn uzywa_wzglednych(scheme: &str) -> bool {
    matches!(scheme, "" | "http" | "https" | "ftp" | "file")
}

fn uzywa_netloc(scheme: &str) -> bool {
    matches!(scheme, "" | "http" | "https" | "ftp" | "file")
}

fn urljoin(baza: &str, url: &str) -> String {
    if baza.is_empty() {
        return url.to_owned();
    }
    if url.is_empty() {
        return baza.to_owned();
    }
    let b = urlsplit(baza);
    let u = urlsplit(url);
    let scheme = if u.scheme.is_empty() {
        b.scheme.clone()
    } else {
        u.scheme.clone()
    };
    if scheme != b.scheme || (!scheme.is_empty() && !uzywa_wzglednych(&scheme)) {
        return url.to_owned();
    }
    let mut netloc = u.netloc.clone();
    if scheme.is_empty() || uzywa_netloc(&scheme) {
        if !netloc.is_empty() {
            return urlunsplit(
                Some(&scheme),
                Some(&netloc),
                &u.path,
                u.query.as_deref(),
                u.fragment.as_deref(),
            );
        }
        netloc = b.netloc.clone();
    }
    if u.path.is_empty() {
        let path = b.path.clone();
        let mut query = u.query.clone();
        let mut fragment = u.fragment.clone();
        if query.is_none() {
            query = b.query.clone();
            if fragment.is_none() {
                fragment = b.fragment.clone();
            }
        }
        return urlunsplit(
            Some(&scheme),
            Some(&netloc),
            &path,
            query.as_deref(),
            fragment.as_deref(),
        );
    }
    let mut base_parts: Vec<&str> = b.path.split('/').collect();
    if base_parts.last().is_some_and(|x| !x.is_empty()) {
        base_parts.pop();
    }
    let segments: Vec<String> = if u.path.starts_with('/') {
        u.path.split('/').map(str::to_owned).collect()
    } else {
        let mut s: Vec<String> = base_parts.iter().map(|x| (*x).to_owned()).collect();
        s.extend(u.path.split('/').map(str::to_owned));
        if s.len() > 1 {
            let koniec = s.len() - 1;
            let srodek: Vec<String> = s[1..koniec].iter().filter(|x| !x.is_empty()).cloned().collect();
            s = std::iter::once(s[0].clone())
                .chain(srodek)
                .chain(std::iter::once(s[koniec].clone()))
                .collect();
        }
        s
    };
    let mut resolved: Vec<String> = Vec::new();
    for seg in &segments {
        if seg == ".." {
            resolved.pop();
        } else if seg == "." {
            continue;
        } else {
            resolved.push(seg.clone());
        }
    }
    if segments.last().is_some_and(|x| x == "." || x == "..") {
        resolved.push(String::new());
    }
    let path = {
        let p = resolved.join("/");
        if p.is_empty() {
            "/".to_owned()
        } else if !netloc.is_empty() && !p.starts_with('/') {
            format!("/{p}")
        } else {
            p
        }
    };
    urlunsplit(
        Some(&scheme),
        Some(&netloc),
        &path,
        u.query.as_deref(),
        u.fragment.as_deref(),
    )
}

fn unquote(tekst: &str) -> String {
    if !tekst.contains('%') {
        return tekst.to_owned();
    }
    let b = tekst.as_bytes();
    let mut dane = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            let h1 = (b[i + 1] as char).to_digit(16);
            let h2 = (b[i + 2] as char).to_digit(16);
            if let (Some(h1), Some(h2)) = (h1, h2) {
                dane.push(((h1 << 4) | h2) as u8);
                i += 3;
                continue;
            }
        }
        dane.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&dane).into_owned()
}

fn zakres_do(max_stron: Option<i64>, dlugosc: usize) -> usize {
    match max_stron {
        None => dlugosc,
        Some(n) if n >= 0 => usize::try_from(n).unwrap_or(usize::MAX).min(dlugosc),
        Some(n) => {
            let od_konca = usize::try_from(n.unsigned_abs()).unwrap_or(usize::MAX);
            dlugosc.saturating_sub(od_konca)
        }
    }
}

pub fn analizuj<E: BladZaleznosci>(
    url: &str,
    max_stron: Option<i64>,
    zaleznosci: &mut dyn Zaleznosci<Blad = E>,
) -> Result<Value, E> {
    let mut url = url.to_owned();
    if !url.starts_with("http") {
        url = format!("https://{url}");
    }
    let (glowna, odp) = czytaj(&url, zaleznosci)?;
    let baza = odp.url;
    let host = urlsplit(&baza).netloc;
    let mut strony: Vec<(String, Strona)> = vec![(baza.clone(), glowna.clone())];
    let mut kolejka: Vec<String> = Vec::new();
    let mut widziane: HashSet<String> = HashSet::new();
    let mut teksty: HashMap<String, String> = HashMap::new();
    let baza_strip = baza.trim_end_matches('/').to_owned();
    for (href, tekst) in glowna.nav.iter().chain(glowna.linki.iter()) {
        let pelny = urljoin(&baza, href);
        let u = pelny.split('#').next().unwrap_or("").to_owned();
        if urlsplit(&u).netloc == host
            && !POMIN_LINKI_RE.is_match(&u)
            && !widziane.contains(&u)
            && u.trim_end_matches('/') != baza_strip
        {
            widziane.insert(u.clone());
            kolejka.push(u.clone());
            teksty.insert(u, tekst.clone());
        }
    }
    let mut posortowane: Vec<(String, bool, usize)> = kolejka
        .into_iter()
        .map(|u| {
            let opis = format!(
                "{} {}",
                urlsplit(&u).path,
                teksty.get(&u).map(String::as_str).unwrap_or("")
            );
            let nie_prio = !PRIORYTET_LINKOW_RE.is_match(&opis);
            let slashy = u.matches('/').count();
            (u, nie_prio, slashy)
        })
        .collect();
    posortowane.sort_by_key(|(_, nie_prio, slashy)| (*nie_prio, *slashy));
    let ile = zakres_do(max_stron, posortowane.len());
    let mut bledy: Vec<String> = Vec::new();
    for (u, _, _) in posortowane.into_iter().take(ile) {
        match czytaj(&u, zaleznosci) {
            Ok((s, _)) => strony.push((u, s)),
            Err(e) if e.czy_polaczenie() || e.czy_blokada() => {
                bledy.push(format!("{u}: {e}"));
            }
            Err(e) => return Err(e),
        }
    }
    let mut obiekty: Vec<Map<String, Value>> = Vec::new();
    for (_, s) in &strony {
        obiekty.extend(jsonld(&s.jsonld));
    }
    let firma = firma_z_jsonld(&obiekty);
    let tekst_calosci = strony
        .iter()
        .map(|(_, s)| s.tekst.join(" "))
        .collect::<Vec<_>>()
        .join(" \n");
    let mut linki: Vec<(String, String)> = Vec::new();
    for (_, s) in &strony {
        for (h, t) in &s.linki {
            linki.push((urljoin(&baza, h), t.clone()));
        }
    }
    let mut telefony: Vec<String> = Vec::new();
    if let Some(t) = firma.get("telefon").filter(|v| prawdziwa(v)) {
        telefony.push(odfiltruj_telefon(&tekst_pythona(t)));
    }
    let mut emaile: Vec<String> = Vec::new();
    if let Some(e) = firma.get("email").filter(|v| prawdziwa(v)) {
        emaile.push(tekst_pythona(e));
    }
    let mut kolejnosc: Vec<(usize, bool, bool)> = strony
        .iter()
        .enumerate()
        .map(|(i, (u, _))| {
            let nie_kontakt = !KONTAKT_URL_RE.is_match(u);
            let nie_baza = u != &baza;
            (i, nie_kontakt, nie_baza)
        })
        .collect();
    kolejnosc.sort_by_key(|(_, nie_kontakt, nie_baza)| (*nie_kontakt, *nie_baza));
    let mut wszystkie_tel: Vec<String> = Vec::new();
    for (idx, _, _) in kolejnosc {
        let (t, m) = kontakty(&strony[idx].1);
        for x in &t {
            if !wszystkie_tel.contains(x) {
                wszystkie_tel.push(x.clone());
            }
        }
        if t.len() <= 4 {
            for x in &t {
                if !telefony.contains(x) {
                    telefony.push(x.clone());
                }
            }
        }
        for x in &m {
            if !emaile.contains(x) {
                emaile.push(x.clone());
            }
        }
    }
    telefony.truncate(3);
    emaile.truncate(3);
    let lokale_tel = if wszystkie_tel.len() > 4 {
        wszystkie_tel.clone()
    } else {
        Vec::new()
    };
    let mut spolecznosci_set: HashSet<String> = HashSet::new();
    for (h, _) in &linki {
        if SOCIAL_RE.is_match(h) {
            spolecznosci_set.insert(h.clone());
        }
    }
    let mut spolecznosci: Vec<String> = spolecznosci_set.into_iter().collect();
    spolecznosci.sort();
    let prywatnosc = linki
        .iter()
        .find(|(h, t)| PRIVACY_RE.is_match(&format!("{h} {t}")))
        .map(|(h, _)| h.clone());
    let mut kolor: Option<String> = glowna
        .meta_get("theme-color")
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let manifest_url = glowna
        .link_rel_get("manifest")
        .and_then(|v| v.first())
        .map(|h| urljoin(&baza, h));
    if let Some(mu) = &manifest_url
        && kolor.is_none()
    {
        match zaleznosci.json_z(mu) {
            Ok(Some(Value::Object(m))) => {
                if let Some(tc) = m.get("theme_color")
                    && prawdziwa(tc)
                {
                    kolor = Some(tekst_pythona(tc));
                }
            }
            Ok(_) => {}
            Err(e) if e.czy_polaczenie() || e.czy_blokada() => {}
            Err(e) => return Err(e),
        }
    }
    let mut logo: Option<String> = firma.get("logo").filter(|v| prawdziwa(v)).map(tekst_pythona);
    if logo.is_none() {
        logo = glowna
            .obrazy
            .iter()
            .find(|(src, opis)| opis.contains("logo") || src.to_lowercase().contains("logo"))
            .map(|(src, _)| urljoin(&baza, src));
    }
    if logo.is_none() {
        let ikony = glowna
            .link_rel_get("apple-touch-icon")
            .filter(|v| !v.is_empty())
            .or_else(|| glowna.link_rel_get("icon").filter(|v| !v.is_empty()));
        if let Some(v) = ikony
            && let Some(pierwsza) = v.first()
        {
            logo = Some(urljoin(&baza, pierwsza));
        }
    }
    if let Some(k) = &kolor
        && DOMYSLNE_KOLORY.contains(&k.to_uppercase().as_str())
    {
        kolor = None;
    }
    if kolor.is_none() {
        kolor = kolor_z_logo(logo.as_deref(), zaleznosci)?;
    }
    if kolor.is_none() {
        kolor = kolor_z_css(&glowna, &baza, &host, zaleznosci)?;
    }
    let tekst_sygnalow = format!(
        "{} {}",
        tekst_calosci,
        linki.iter().map(|(h, _)| h.as_str()).collect::<Vec<_>>().join(" ")
    );
    let mut sygnaly = Map::new();
    for (nazwa, re) in WZORY_SYGNALOW.iter() {
        let mut liczba = 0i64;
        let mut pierwszy: Option<String> = None;
        for m in re.find_iter(&tekst_sygnalow) {
            if pierwszy.is_none() {
                pierwszy = Some(m.as_str().to_owned());
            }
            liczba += 1;
        }
        if liczba > 0 {
            let mut v = Map::new();
            v.insert("trafien".to_owned(), Value::Number(liczba.into()));
            v.insert("przyklad".to_owned(), Value::String(pierwszy.unwrap_or_default()));
            sygnaly.insert((*nazwa).to_owned(), Value::Object(v));
        }
    }
    let mut pozycje: Vec<Map<String, Value>> = Vec::new();
    let mut indeksy_pozycji: HashMap<String, usize> = HashMap::new();
    for (s_url, s) in &strony {
        for (i, fragment) in s.tekst.iter().enumerate() {
            if i == 0 {
                continue;
            }
            let Some(m) = CENA_RE.find(fragment) else {
                continue;
            };
            let prefiks = &fragment[..m.start()];
            let nazwa_strip = prefiks.trim_matches(|c| matches!(c, ' ' | ':' | '–' | '-'));
            let nazwa_raw = if nazwa_strip.is_empty() {
                s.tekst[i - 1].clone()
            } else {
                nazwa_strip.to_owned()
            };
            let dlugosc = nazwa_raw.chars().count();
            if !(3..=80).contains(&dlugosc) || CENA_RE.is_match(&nazwa_raw) {
                continue;
            }
            let nazwa = system::py_split(&nazwa_raw).collect::<Vec<_>>().join(" ");
            let mut p = Map::new();
            p.insert("nazwa".to_owned(), Value::String(nazwa.clone()));
            p.insert("cena".to_owned(), Value::String(m.as_str().to_owned()));
            p.insert("zrodlo".to_owned(), Value::String(s_url.clone()));
            if let Some(&idx) = indeksy_pozycji.get(&nazwa) {
                pozycje[idx] = p;
            } else {
                indeksy_pozycji.insert(nazwa, pozycje.len());
                pozycje.push(p);
            }
        }
    }
    pozycje.truncate(60);
    if !sygnaly.contains_key("menu") && pozycje.len() >= 5 {
        let mut v = Map::new();
        v.insert("trafien".to_owned(), Value::Number((pozycje.len() as i64).into()));
        let przyklad = pozycje
            .first()
            .and_then(|p| p.get("nazwa"))
            .cloned()
            .unwrap_or(Value::Null);
        v.insert("przyklad".to_owned(), przyklad);
        sygnaly.insert("menu".to_owned(), Value::Object(v));
    }
    let mut mocne_sygnaly: HashSet<String> = HashSet::new();
    for (k, v) in sygnaly.iter() {
        if GLOWNE_SYGNALY.contains(&k.as_str()) {
            let prog = PROG_MOCNY
                .iter()
                .find(|(n, _)| *n == k.as_str())
                .map(|(_, p)| *p)
                .unwrap_or(1);
            let traf = v.get("trafien").and_then(Value::as_i64).unwrap_or(0);
            if traf >= prog {
                mocne_sygnaly.insert(k.clone());
            }
        }
    }
    let mut funkcje: Vec<Map<String, Value>> = Vec::new();
    let mut mocne_ile = 0usize;
    for (nazwa, potrzebne, opis, moduly, uprawnienie) in FUNKCJE {
        let uzasadnienie: Vec<&str> = potrzebne.iter().copied().filter(|x| sygnaly.contains_key(*x)).collect();
        if nazwa == "linki-ze-strony" || !uzasadnienie.is_empty() {
            let mocna = uzasadnienie.iter().any(|x| mocne_sygnaly.contains(*x))
                || (nazwa == "oferta-offline" && pozycje.len() >= 5);
            if mocna {
                mocne_ile += 1;
            }
            let mut f = Map::new();
            f.insert("funkcja".to_owned(), Value::String(nazwa.to_owned()));
            f.insert("opis".to_owned(), Value::String(opis.to_owned()));
            f.insert(
                "sygnaly".to_owned(),
                Value::Array(uzasadnienie.iter().map(|s| Value::String((*s).to_owned())).collect()),
            );
            f.insert(
                "moduly".to_owned(),
                Value::Array(moduly.iter().map(|s| Value::String((*s).to_owned())).collect()),
            );
            f.insert(
                "uprawnienie".to_owned(),
                uprawnienie.map_or(Value::Null, |u| Value::String(u.to_owned())),
            );
            f.insert("mocna".to_owned(), Value::Bool(mocna));
            funkcje.push(f);
        }
    }
    let mut mocne_sygnaly_vec: Vec<String> = mocne_sygnaly.iter().cloned().collect();
    mocne_sygnaly_vec.sort();
    let akcja = if mocne_sygnaly_vec.is_empty() {
        "kontakt".to_owned()
    } else {
        mocne_sygnaly_vec.join(", ")
    };
    let mut ekrany: Vec<Map<String, Value>> = Vec::new();
    let mut start = Map::new();
    start.insert("trasa".to_owned(), Value::String("/".to_owned()));
    start.insert("tytul".to_owned(), Value::String("Start".to_owned()));
    start.insert(
        "zawartosc".to_owned(),
        Value::String(format!("najważniejsza akcja ({akcja}), godziny, nowości")),
    );
    ekrany.push(start);
    let gora = glowna.nav_poziom.iter().copied().min().unwrap_or(0);
    for i in 0..glowna.nav.len().min(40) {
        if glowna.nav_poziom.get(i).copied().unwrap_or(0) > gora || ekrany.len() >= 7 {
            continue;
        }
        let (href, tekst) = &glowna.nav[i];
        let t = tekst.to_lowercase();
        let adres = urljoin(&baza, href);
        let adres = adres.split('#').next().unwrap_or("").to_owned();
        if EKRAN_RE.is_match(&t)
            || system::py_strip(tekst).is_empty()
            || adres.trim_end_matches('/') == baza.trim_end_matches('/')
            || urlsplit(&adres).netloc != host
        {
            continue;
        }
        let slug = slug_z(&ml_ascii(&t), 24);
        if slug.is_empty() {
            continue;
        }
        let trasa = format!("/{slug}");
        if ekrany
            .iter()
            .any(|e| e.get("trasa").and_then(Value::as_str) == Some(trasa.as_str()))
        {
            continue;
        }
        let mut pod: Vec<String> = Vec::new();
        for j in (i + 1)..glowna.nav.len() {
            if glowna.nav_poziom.get(j).copied().unwrap_or(0) <= gora {
                break;
            }
            pod.push(glowna.nav[j].1.clone());
        }
        let zawartosc = if pod.is_empty() {
            format!("treść z {adres}")
        } else {
            let kategorie = pod.iter().take(6).cloned().collect::<Vec<_>>().join(", ");
            let wielokropek = if pod.len() > 6 { "…" } else { "" };
            format!("kategorie: {kategorie}{wielokropek}; treść z {adres}")
        };
        let tytul: String = system::py_strip(tekst).chars().take(30).collect();
        let mut e = Map::new();
        e.insert("trasa".to_owned(), Value::String(trasa));
        e.insert("tytul".to_owned(), Value::String(tytul));
        e.insert("zawartosc".to_owned(), Value::String(zawartosc));
        ekrany.push(e);
    }
    ekrany.truncate(8);
    let domena = host.strip_prefix("www.").unwrap_or(host.as_str()).to_owned();
    let bundle = if domena.is_empty() {
        String::new()
    } else {
        let mut czesci: Vec<&str> = domena.split('.').collect();
        czesci.reverse();
        format!("{}.app", czesci.join("."))
    };
    let nazwa_firmy: String = if let Some(v) = firma.get("nazwa").filter(|v| prawdziwa(v)) {
        tekst_pythona(v)
    } else if let Some(v) = glowna.meta_get("og:site_name").filter(|s| !s.is_empty()) {
        v.to_owned()
    } else {
        let title = system::py_split(&glowna.tytul).collect::<Vec<_>>().join(" ");
        let a = title.split(" | ").next().unwrap_or("");
        let b = a.split(" – ").next().unwrap_or("");
        let c = b.split(" - ").next().unwrap_or("");
        c.chars().take(40).collect()
    };
    let desc = glowna
        .meta_get("description")
        .filter(|s| !s.is_empty())
        .or_else(|| glowna.meta_get("og:description").filter(|s| !s.is_empty()))
        .unwrap_or("");
    let opis = czysty_opis(desc, 120, &nazwa_firmy);
    let data = zaleznosci.dzis()?;
    let mut firma_wynik = firma.clone();
    firma_wynik.insert(
        "telefony".to_owned(),
        Value::Array(telefony.into_iter().map(Value::String).collect()),
    );
    firma_wynik.insert(
        "emaile".to_owned(),
        Value::Array(emaile.into_iter().map(Value::String).collect()),
    );
    firma_wynik.insert(
        "prywatnosc".to_owned(),
        prywatnosc
            .as_ref()
            .map_or(Value::Null, |p| Value::String(urljoin(&baza, p))),
    );
    let mut marka = Map::new();
    marka.insert("kolor".to_owned(), kolor.map_or(Value::Null, Value::String));
    marka.insert("logo".to_owned(), logo.map_or(Value::Null, Value::String));
    marka.insert("manifest".to_owned(), manifest_url.map_or(Value::Null, Value::String));
    let menu_strony = Value::Array(
        glowna
            .nav
            .iter()
            .take(20)
            .map(|(h, t)| {
                let mut m = Map::new();
                m.insert("tekst".to_owned(), Value::String(t.clone()));
                m.insert("adres".to_owned(), Value::String(urljoin(&baza, h)));
                Value::Object(m)
            })
            .collect(),
    );
    let formularze: usize = strony.iter().map(|(_, s)| s.formularze).sum();
    let lokale_telefony = Value::Array(lokale_tel.into_iter().take(400).map(Value::String).collect());
    let funkcje_val = Value::Array(funkcje.into_iter().map(Value::Object).collect());
    let ekrany_val = Value::Array(ekrany.into_iter().map(Value::Object).collect());
    let bledy_val = Value::Array(bledy.into_iter().map(Value::String).collect());
    let spolecznosci_val = Value::Array(spolecznosci.into_iter().map(Value::String).collect());
    let pozycje_val = Value::Array(pozycje.into_iter().map(Value::Object).collect());
    let mut wynik = Map::new();
    wynik.insert("url".to_owned(), Value::String(url));
    wynik.insert("url_koncowy".to_owned(), Value::String(baza));
    wynik.insert("data".to_owned(), Value::String(data));
    wynik.insert("stron".to_owned(), Value::Number((strony.len() as i64).into()));
    wynik.insert("bledy".to_owned(), bledy_val);
    wynik.insert("nazwa".to_owned(), Value::String(nazwa_firmy));
    wynik.insert("opis".to_owned(), Value::String(opis));
    wynik.insert("firma".to_owned(), Value::Object(firma_wynik));
    wynik.insert("marka".to_owned(), Value::Object(marka));
    wynik.insert("spolecznosci".to_owned(), spolecznosci_val);
    wynik.insert("menu_strony".to_owned(), menu_strony);
    wynik.insert("formularze".to_owned(), Value::Number((formularze as i64).into()));
    wynik.insert("sygnaly".to_owned(), Value::Object(sygnaly));
    wynik.insert("pozycje".to_owned(), pozycje_val);
    wynik.insert("lokale_telefony".to_owned(), lokale_telefony);
    wynik.insert("funkcje".to_owned(), funkcje_val);
    wynik.insert("mocnych_funkcji".to_owned(), Value::Number((mocne_ile as i64).into()));
    wynik.insert("ryzyko_4_2".to_owned(), Value::Bool(mocne_ile < 3));
    wynik.insert("ekrany".to_owned(), ekrany_val);
    wynik.insert("domena".to_owned(), Value::String(domena));
    wynik.insert("bundle".to_owned(), Value::String(bundle));
    Ok(Value::Object(wynik))
}

fn prefiks_python(s: &str, limit: i64) -> String {
    let dlugosc = s.chars().count() as i64;
    let koniec = if limit >= 0 {
        limit.min(dlugosc)
    } else {
        (dlugosc + limit).max(0)
    };
    s.chars().take(koniec as usize).collect()
}

pub fn czysty_opis(t: &str, limit: i64, nazwa: &str) -> String {
    let mut zdania: Vec<String> = Vec::new();
    for z in OZDOBNIKI_RE.split(t) {
        let z = system::py_split(z).collect::<Vec<_>>().join(" ");
        let z = z.trim_matches(|c| matches!(c, ' ' | '-' | '–' | '|' | ':' | ','));
        let z = if !nazwa.is_empty() && z.to_lowercase().starts_with(&nazwa.to_lowercase()) {
            let reszta: String = z.chars().skip(nazwa.chars().count()).collect();
            reszta
                .trim_matches(|c| matches!(c, ' ' | '-' | '–' | '|' | ':' | ','))
                .to_owned()
        } else {
            z.to_owned()
        };
        if !z.is_empty() && !WEZWANIA_RE.is_match(&z) {
            let mut znaki = z.chars();
            if let Some(pierwszy) = znaki.next() {
                let gora: String = pierwszy.to_uppercase().collect();
                zdania.push(format!("{gora}{}", znaki.as_str()));
            }
        }
    }
    let mut t = zdania
        .iter()
        .map(|x| {
            if x.ends_with('!') || x.ends_with('?') {
                x.clone()
            } else {
                x.trim_end_matches('.').to_owned()
            }
        })
        .collect::<Vec<_>>()
        .join(". ");
    if !t.is_empty() && !matches!(t.chars().last(), Some('.' | '!' | '?' | '…')) {
        t.push('.');
    }
    if t.chars().count() as i64 > limit {
        let prefiks = prefiks_python(&t, limit);
        let przyciety = match prefiks.rsplit_once(' ') {
            Some((przed, _)) => przed.to_owned(),
            None => prefiks,
        };
        let przyciety = przyciety.trim_end_matches([',', ';', ':', '-', '–']);
        t = format!("{przyciety}…");
    }
    t
}

pub fn ml_ascii(t: &str) -> String {
    zloz(t).chars().filter(|c| c.is_ascii()).collect()
}

fn slug_z(t: &str, max: usize) -> String {
    let s = SLUG_RE.replace_all(t, "-");
    let s = s.trim_matches('-');
    s.chars().take(max).collect()
}

fn bundle_z(bundle: &str) -> String {
    bundle
        .to_lowercase()
        .replace('-', "")
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '.')
        .collect()
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(m) => m
            .get(klucz)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, format!("'{klucz}'"))),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "'{}' object is not subscriptable",
                jarvo_fundament::json::typ_pythona(inne)
            ),
        )),
    }
}

fn pole_get<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
    match v {
        Value::Object(m) => Ok(m.get(klucz)),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!(
                "'{}' object has no attribute 'get'",
                jarvo_fundament::json::typ_pythona(inne)
            ),
        )),
    }
}

fn tablica(v: &Value) -> Result<&Vec<Value>, Blad> {
    v.as_array().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", jarvo_fundament::json::typ_pythona(v)),
        )
    })
}

fn q(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawdziwa(x) => dumps(x, false, false, None),
        _ => dumps(&Value::String(String::new()), false, false, None),
    }
}

fn brak(v: Option<&Value>, co: &str) -> String {
    if v.is_some_and(prawdziwa) {
        String::new()
    } else {
        format!("   # JARVO-TODO: {co}; strona go nie podaje")
    }
}

fn pierwszy_element(v: Option<&Value>) -> Option<&Value> {
    match v {
        Some(Value::Array(a)) if !a.is_empty() => Some(&a[0]),
        _ => None,
    }
}

pub fn aplikacja_yaml(r: &Value) -> Result<String, Blad> {
    let firma = pole(r, "firma")?;
    let nazwa_val = pole(r, "nazwa")?;
    let domena_val = pole(r, "domena")?;
    let nazwa_zrodlo = if prawdziwa(nazwa_val) {
        tekst_pythona(nazwa_val)
    } else {
        tekst_pythona(domena_val)
    };
    let nazwa: String = nazwa_zrodlo.chars().take(30).collect();
    let slug = {
        let s = slug_z(&ml_ascii(&nazwa), 30);
        if s.is_empty() { "aplikacja".to_owned() } else { s }
    };
    let bundle = bundle_z(&tekst_pythona(pole(r, "bundle")?));
    let marka = pole(r, "marka")?;
    let kolor_val = pole(marka, "kolor")?;
    let kolor_str = if prawdziwa(kolor_val) {
        tekst_pythona(kolor_val)
    } else {
        String::new()
    };
    let kolor = if KOLOR_RE.is_match(&kolor_str) {
        kolor_str
    } else {
        "#2F5BEA".to_owned()
    };
    let kolor_komentarz = if prawdziwa(kolor_val) {
        ""
    } else {
        "   # JARVO-TODO: kolor marki nie znaleziony na stronie (brand kit?)"
    };
    let opis_val = pole(r, "opis")?;
    let opis_zrodlo = if prawdziwa(opis_val) {
        tekst_pythona(opis_val)
    } else {
        String::new()
    };
    let opis: String = opis_zrodlo.chars().take(120).collect();
    let url = tekst_pythona(pole(r, "url")?);
    let data = tekst_pythona(pole(r, "data")?);
    let url_koncowy = tekst_pythona(pole(r, "url_koncowy")?);
    let strona = url_koncowy.trim_end_matches('/').to_owned();
    let nazwa_firmy = match pole_get(firma, "nazwa")? {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => nazwa.clone(),
    };
    let adres = pole_get(firma, "adres")?;
    let emaile = pole_get(firma, "emaile")?;
    let telefony = pole_get(firma, "telefony")?;
    let email_pierwszy = pierwszy_element(emaile);
    let telefon_pierwszy = pierwszy_element(telefony);
    let prywatnosc = pole_get(firma, "prywatnosc")?;
    let nazwa_q = q(Some(&Value::String(nazwa.clone())));
    let opis_q = q(Some(&Value::String(opis)));
    let kolor_q = q(Some(&Value::String(kolor)));
    let nazwa_firmy_q = q(Some(&Value::String(nazwa_firmy)));
    let adres_q = q(adres);
    let email_q = q(email_pierwszy);
    let telefon_q = q(telefon_pierwszy);
    let strona_q = q(Some(&Value::String(strona)));
    let prywatnosc_q = q(prywatnosc);
    let brak_adres = brak(adres, "adres firmy (karta sklepu, DSA)");
    let brak_email = brak(emaile, "e-mail firmy, wymagany przez sklepy i RODO (od właściciela)");
    let brak_telefon = brak(telefony, "telefon firmy (od właściciela)");
    Ok(format!(
        r#"# Z `ze_strony.py analizuj {url}` ({data}): sprawdź każde pole, zanim powstanie aplikacja.
nazwa: {nazwa_q}
slug: {slug}
bundle: {bundle}                  # nie do zmiany po pierwszym wgraniu
opis: {opis_q}
kolor_glowny: {kolor_q}{kolor_komentarz}
wlasciciel_expo: ""
firma:
  nazwa: {nazwa_firmy_q}
  adres: {adres_q}{brak_adres}
  email: {email_q}{brak_email}
  telefon: {telefon_q}{brak_telefon}
  strona: {strona_q}
  prywatnosc_url: {prywatnosc_q}
  usuwanie_konta_url: ""
"#
    ))
}

pub fn zgodnosc_yaml(r: &Value) -> Result<String, Blad> {
    let funkcje = tablica(pole(r, "funkcje")?)?;
    let mut uprawnienia: Vec<String> = Vec::new();
    for f in funkcje {
        let upr = pole(f, "uprawnienie")?;
        let mocna = pole(f, "mocna")?;
        if prawdziwa(upr) && prawdziwa(mocna) {
            let u = tekst_pythona(upr);
            if !uprawnienia.contains(&u) {
                uprawnienia.push(u);
            }
        }
    }
    uprawnienia.sort();
    let powody = uprawnienia
        .iter()
        .filter(|u| u.as_str() != "powiadomienia")
        .map(|u| format!("  {u}: \"JARVO-TODO: konkretny polski powód z nazwą funkcji (≥ 40 znaków)\""))
        .collect::<Vec<_>>()
        .join("\n");
    let powody = if powody.is_empty() { "  {}".to_owned() } else { powody };
    let sygnaly = pole(r, "sygnaly")?;
    let sygnaly_map = sygnaly.as_object().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "argument of type '{}' is not iterable",
                jarvo_fundament::json::typ_pythona(sygnaly)
            ),
        )
    })?;
    let mut platnosci: Vec<Value> = Vec::new();
    if sygnaly_map.contains_key("sklep") || sygnaly_map.contains_key("zamowienia") {
        platnosci.push(Value::String("fizyczne".to_owned()));
    }
    if sygnaly_map.contains_key("rezerwacje") {
        platnosci.push(Value::String("uslugi".to_owned()));
    }
    let platnosci_json = dumps(&Value::Array(platnosci), true, false, None);
    let uprawnienia_json = dumps(
        &Value::Array(uprawnienia.iter().map(|u| Value::String(u.clone())).collect()),
        true,
        false,
        None,
    );
    let data = tekst_pythona(pole(r, "data")?);
    Ok(format!(
        r#"# Szkic profilu zgodności z `ze_strony.py` ({data}): decyzje należą do właściciela, sprawdź każde pole.
logowanie: []                 # konto tylko, gdy funkcja go naprawdę wymaga (Apple 5.1.1(v): katalog bez logowania)
platnosci: {platnosci_json}
tresci_uzytkownikow: false
ai: false
uprawnienia: {uprawnienia_json}
powody:
{powody}
branza: zwykla
tablet: false
"#
    ))
}

pub fn plan_md(r: &Value) -> Result<String, Blad> {
    let nazwa = tekst_pythona(pole(r, "nazwa")?);
    let url_koncowy = tekst_pythona(pole(r, "url_koncowy")?);
    let stron = tekst_pythona(pole(r, "stron")?);
    let data = tekst_pythona(pole(r, "data")?);
    let sygnaly = pole(r, "sygnaly")?;
    let sygnaly_map = sygnaly.as_object().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "'{}' object has no attribute 'items'",
                jarvo_fundament::json::typ_pythona(sygnaly)
            ),
        )
    })?;
    let mut sygnaly_czesci: Vec<String> = Vec::new();
    for (k, v) in sygnaly_map {
        let traf = pole(v, "trafien")?;
        let n = traf.as_i64().or_else(|| traf.as_u64().map(|u| u as i64)).unwrap_or(0);
        sygnaly_czesci.push(format!("{k} ({n})"));
    }
    let sygnaly_tekst = if sygnaly_czesci.is_empty() {
        "brak".to_owned()
    } else {
        sygnaly_czesci.join(", ")
    };
    let mut l: Vec<String> = Vec::new();
    l.push(format!("# {nazwa}: aplikacja ze strony {url_koncowy}"));
    l.push(String::new());
    l.push(format!("Przeczytano {stron} stron ({data}). Sygnały: {sygnaly_tekst}"));
    l.push(String::new());
    if prawdziwa(pole(r, "ryzyko_4_2")?) {
        let mocnych = tekst_pythona(pole(r, "mocnych_funkcji")?);
        l.push(format!(
            "> ⚠ Tylko {mocnych} funkcje natywne z mocnym sygnałem. Aplikacja, która powtarza stronę, odpada w recenzji Apple (4.2). Najpierw `natywna-czy-pwa`: PWA albo karta w Wallet mogą wystarczyć."
        ));
        l.push(String::new());
    }
    l.push("## Funkcje natywne (więcej niż strona)".to_owned());
    l.push(String::new());
    l.push("| Funkcja | Dlaczego | Moduły | Sygnał |".to_owned());
    l.push("|---|---|---|---|".to_owned());
    for f in tablica(pole(r, "funkcje")?)? {
        let funkcja = tekst_pythona(pole(f, "funkcja")?);
        let gwiazdka = if prawdziwa(pole(f, "mocna")?) { " ★" } else { "" };
        let opis = tekst_pythona(pole(f, "opis")?);
        let moduly: Vec<String> = tablica(pole(f, "moduly")?)?.iter().map(tekst_pythona).collect();
        let moduly_tekst = if moduly.is_empty() {
            "—".to_owned()
        } else {
            moduly.join(", ")
        };
        let syg: Vec<String> = tablica(pole(f, "sygnaly")?)?.iter().map(tekst_pythona).collect();
        let syg_tekst = if syg.is_empty() {
            "zawsze".to_owned()
        } else {
            syg.join(", ")
        };
        l.push(format!(
            "| {funkcja}{gwiazdka} | {opis} | {moduly_tekst} | {syg_tekst} |"
        ));
    }
    l.push(String::new());
    l.push("★ = mocny sygnał ze strony. Bez ★ tylko, gdy właściciel potwierdzi potrzebę.".to_owned());
    l.push(String::new());
    l.push("## Ekrany".to_owned());
    l.push(String::new());
    l.push("| Trasa | Tytuł | Zawartość |".to_owned());
    l.push("|---|---|---|".to_owned());
    for e in tablica(pole(r, "ekrany")?)? {
        let trasa = tekst_pythona(pole(e, "trasa")?);
        let tytul = tekst_pythona(pole(e, "tytul")?);
        let zawartosc = tekst_pythona(pole(e, "zawartosc")?);
        l.push(format!("| `{trasa}` | {tytul} | {zawartosc} |"));
    }
    l.push("| `/wiecej` | Więcej | kontakt, prywatność, strona (szablon) |".to_owned());
    l.push(String::new());
    l.push("## Treści".to_owned());
    let pozycje = tablica(pole(r, "pozycje")?)?;
    l.push(format!("- pozycje oferty z cenami: {} (`tresci.json`)", pozycje.len()));
    let firma = pole(r, "firma")?;
    let telefony = tablica(pole(firma, "telefony")?)?;
    let emaile = tablica(pole(firma, "emaile")?)?;
    let kontakty: Vec<String> = telefony.iter().chain(emaile.iter()).map(tekst_pythona).collect();
    let kontakty_tekst = if kontakty.is_empty() {
        "nie znaleziono".to_owned()
    } else {
        kontakty.join(", ")
    };
    let adres = pole_get(firma, "adres")?
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| "—".to_owned());
    l.push(format!("- kontakt: {kontakty_tekst}; adres: {adres}"));
    let lokale = tablica(pole(r, "lokale_telefony")?)?;
    if lokale.is_empty() {
        l.push("- lokale: jeden adres".to_owned());
    } else {
        l.push(format!(
            "- lokale (sieć): {} numerów (`tresci.json`, do ekranu „Znajdź lokal”)",
            lokale.len()
        ));
    }
    let godziny: Vec<String> = match pole_get(firma, "godziny")? {
        Some(Value::Array(a)) => a.iter().filter(|x| prawdziwa(x)).map(tekst_pythona).collect(),
        Some(Value::String(s)) if !s.is_empty() => s.chars().map(|c| c.to_string()).collect(),
        _ => Vec::new(),
    };
    let godziny_tekst = if godziny.is_empty() {
        "nie znaleziono".to_owned()
    } else {
        godziny.join("; ")
    };
    l.push(format!("- godziny: {godziny_tekst}"));
    let prywatnosc = pole_get(firma, "prywatnosc")?
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| "brak (praca dla Weba, wymagana przez sklepy)".to_owned());
    l.push(format!("- polityka prywatności: {prywatnosc}"));
    let marka = pole(r, "marka")?;
    let kolor = pole(marka, "kolor")?;
    let kolor_tekst = if prawdziwa(kolor) {
        tekst_pythona(kolor)
    } else {
        "brak".to_owned()
    };
    let logo = pole(marka, "logo")?;
    let logo_tekst = if prawdziwa(logo) {
        tekst_pythona(logo)
    } else {
        "brak".to_owned()
    };
    l.push(format!("- kolor marki: {kolor_tekst}, logo: {logo_tekst}"));
    l.push(String::new());
    l.push("## Prace dla Weba (`jarvo-web`)".to_owned());
    l.push(
        "- pliki `/.well-known/apple-app-site-association` i `assetlinks.json` (linki ze strony otwierają aplikację),"
            .to_owned(),
    );
    l.push("- baner aplikacji (`apple-itunes-app`) i odznaki sklepów po wydaniu,".to_owned());
    l.push("- strona usuwania konta, jeśli aplikacja będzie mieć konta.".to_owned());
    l.push(String::new());
    l.push("## Dalej".to_owned());
    l.push("1. Właściciel potwierdza funkcje (★) i ekrany; powody uprawnień w `zgodnosc.yaml`.".to_owned());
    l.push("2. `zgodnosc.py` → `aplikacja.py nowa <katalog> --aplikacja aplikacja.yaml --zgodnosc zgodnosc.yaml --logo …`.".to_owned());
    l.push("3. Ekrany z planu, treści z `tresci.json`, potem bramka i pakiet do sklepów.".to_owned());
    if let Some(Value::Array(bledy)) = r.get("bledy")
        && !bledy.is_empty()
    {
        l.push(String::new());
        l.push("## Nie przeczytano".to_owned());
        for b in bledy.iter().take(10) {
            l.push(format!("- {}", tekst_pythona(b)));
        }
    }
    Ok(format!("{}\n", l.join("\n")))
}

fn usage_top(prog: &str) -> String {
    format!("usage: {prog} [-h] {{analizuj}} ...")
}

fn usage_analizuj(prog: &str) -> String {
    format!("usage: {prog} analizuj [-h] [--strony STRONY] [--out OUT] url")
}

fn pomoc_top(prog: &str) -> String {
    format!(
        "{}\n\n{OPIS}\npositional arguments:\n  {{analizuj}}\n\noptions:\n  -h, --help  show this help message and exit\n",
        usage_top(prog)
    )
}

fn pomoc_analizuj(prog: &str) -> String {
    format!(
        "{}\n\npositional arguments:\n  url\n\noptions:\n  -h, --help       show this help message and exit\n  --strony STRONY\n  --out OUT\n",
        usage_analizuj(prog)
    )
}

fn blad_argumentu(usage: &str, przedrostek: &str, tekst: &str) -> String {
    format!("{usage}\n{przedrostek}: error: {tekst}\n")
}

fn brak_wartosci(prog: &str, opcja: &str) -> String {
    blad_argumentu(
        &usage_analizuj(prog),
        &format!("{prog} analizuj"),
        &format!("argument {opcja}: expected one argument"),
    )
}

fn czy_ujemna_liczba(arg: &str) -> bool {
    let Some(reszta) = arg.strip_prefix('-') else {
        return false;
    };
    if !reszta.is_empty() && reszta.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    match reszta.split_once('.') {
        Some((przed, po)) => {
            !po.is_empty() && po.bytes().all(|b| b.is_ascii_digit()) && przed.bytes().all(|b| b.is_ascii_digit())
        }
        None => false,
    }
}

fn wyglada_na_opcje(arg: &str) -> bool {
    if arg == "--" {
        return true;
    }
    if arg.is_empty() || !arg.starts_with('-') || arg == "-" {
        return false;
    }
    if czy_ujemna_liczba(arg) || arg.contains(' ') {
        return false;
    }
    true
}

fn rozwiaz_dluga<'a>(opcja: &str, znane: &[&'a str]) -> Result<Option<&'a str>, Vec<&'a str>> {
    if let Some(dokladna) = znane.iter().copied().find(|z| *z == opcja) {
        return Ok(Some(dokladna));
    }
    let dopasowania: Vec<&'a str> = znane.iter().copied().filter(|z| z.starts_with(opcja)).collect();
    match dopasowania.len() {
        0 => Ok(None),
        1 => Ok(Some(dopasowania[0])),
        _ => Err(dopasowania),
    }
}

fn parsuj_int_python(tekst: &str) -> Option<i64> {
    let s = system::py_strip(tekst);
    if s.is_empty() {
        return None;
    }
    let mut znak: i128 = 1;
    let mut iter = s.chars().peekable();
    if let Some(&pierwszy) = iter.peek() {
        if pierwszy == '+' {
            iter.next();
        } else if pierwszy == '-' {
            znak = -1;
            iter.next();
        }
    }
    let mut cyfry = String::new();
    let mut poprzednia_cyfra = false;
    while let Some(znak_tekstu) = iter.next() {
        if znak_tekstu == '_' {
            if !poprzednia_cyfra || iter.peek().copied().and_then(wartosc_cyfry).is_none() {
                return None;
            }
            poprzednia_cyfra = false;
        } else {
            let cyfra = wartosc_cyfry(znak_tekstu)?;
            cyfry.push(char::from_digit(cyfra, 10)?);
            poprzednia_cyfra = true;
        }
    }
    if !poprzednia_cyfra {
        return None;
    }
    let mut wartosc: i128 = 0;
    for cyfra in cyfry.bytes() {
        wartosc = wartosc * 10 + i128::from(cyfra - b'0');
        if wartosc > i128::from(i64::MAX) + 1 {
            return Some(if znak < 0 { i64::MIN } else { i64::MAX });
        }
    }
    let wynik = znak * wartosc;
    Some(wynik.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Polecenie {
    url: String,
    strony: i64,
    out: Option<String>,
}

enum WynikAnalizuj {
    Polecenie(Polecenie),
    Pomoc(String),
    Blad(String),
    Nieznane(Vec<String>),
}

fn parsuj_analizuj(prog: &str, reszta: &[String]) -> WynikAnalizuj {
    let mut url: Option<String> = None;
    let mut strony: i64 = 12;
    let mut out: Option<String> = None;
    let mut extra: Vec<String> = Vec::new();
    let mut po_kresce = false;
    let mut i = 0usize;
    while i < reszta.len() {
        let arg = &reszta[i];
        if !po_kresce && arg == "--" {
            po_kresce = true;
            i += 1;
            continue;
        }
        if !po_kresce && arg == "-h" {
            return WynikAnalizuj::Pomoc(pomoc_analizuj(prog));
        }
        if !po_kresce && arg.starts_with("--") && !arg.contains(' ') {
            let (opcja, jawny) = match arg.split_once('=') {
                Some((o, w)) => (o, Some(w)),
                None => (arg.as_str(), None),
            };
            if opcja.len() > 2 {
                match rozwiaz_dluga(opcja, &["--help", "--strony", "--out"]) {
                    Ok(Some(kanon)) => {
                        if kanon == "--help" {
                            if let Some(w) = jawny {
                                return WynikAnalizuj::Blad(blad_argumentu(
                                    &usage_analizuj(prog),
                                    &format!("{prog} analizuj"),
                                    &format!(
                                        "argument -h/--help: ignored explicit argument {}",
                                        system::repr_napisu(w)
                                    ),
                                ));
                            }
                            return WynikAnalizuj::Pomoc(pomoc_analizuj(prog));
                        }
                        let wartosc = if let Some(w) = jawny {
                            w.to_owned()
                        } else if i + 1 < reszta.len() && !wyglada_na_opcje(&reszta[i + 1]) {
                            i += 1;
                            reszta[i].clone()
                        } else {
                            return WynikAnalizuj::Blad(brak_wartosci(prog, kanon));
                        };
                        if kanon == "--strony" {
                            let Some(liczba) = parsuj_int_python(&wartosc) else {
                                return WynikAnalizuj::Blad(blad_argumentu(
                                    &usage_analizuj(prog),
                                    &format!("{prog} analizuj"),
                                    &format!(
                                        "argument --strony: invalid int value: {}",
                                        system::repr_napisu(&wartosc)
                                    ),
                                ));
                            };
                            strony = liczba;
                        } else {
                            out = Some(wartosc);
                        }
                    }
                    Ok(None) => {
                        extra.push(arg.clone());
                    }
                    Err(dopasowania) => {
                        return WynikAnalizuj::Blad(blad_argumentu(
                            &usage_analizuj(prog),
                            &format!("{prog} analizuj"),
                            &format!("ambiguous option: {opcja} could match {}", dopasowania.join(", ")),
                        ));
                    }
                }
                i += 1;
                continue;
            }
        }
        if !po_kresce && wyglada_na_opcje(arg) {
            extra.push(arg.clone());
        } else if url.is_none() {
            url = Some(arg.clone());
        } else {
            extra.push(arg.clone());
        }
        i += 1;
    }
    let Some(url) = url else {
        return WynikAnalizuj::Blad(blad_argumentu(
            &usage_analizuj(prog),
            &format!("{prog} analizuj"),
            "the following arguments are required: url",
        ));
    };
    if !extra.is_empty() {
        return WynikAnalizuj::Nieznane(extra);
    }
    WynikAnalizuj::Polecenie(Polecenie { url, strony, out })
}

fn parsuj_argv(argv: &[String], prog: &str) -> Result<Result<Polecenie, String>, String> {
    let mut extras: Vec<String> = Vec::new();
    let mut po_kresce = false;
    let mut i = 0usize;
    while i < argv.len() {
        let arg = &argv[i];
        if !po_kresce {
            if arg == "--" {
                po_kresce = true;
                i += 1;
                continue;
            }
            if arg == "-h" {
                return Ok(Err(pomoc_top(prog)));
            }
            if arg.starts_with("--") && !arg.contains(' ') {
                let (opcja, jawny) = match arg.split_once('=') {
                    Some((o, w)) => (o, Some(w)),
                    None => (arg.as_str(), None),
                };
                if opcja.len() > 2 && "--help".starts_with(opcja) {
                    if let Some(w) = jawny {
                        return Err(blad_argumentu(
                            &usage_top(prog),
                            prog,
                            &format!(
                                "argument -h/--help: ignored explicit argument {}",
                                system::repr_napisu(w)
                            ),
                        ));
                    }
                    return Ok(Err(pomoc_top(prog)));
                }
                extras.push(arg.clone());
                i += 1;
                continue;
            }
            if wyglada_na_opcje(arg) {
                extras.push(arg.clone());
                i += 1;
                continue;
            }
        }
        if arg != "analizuj" {
            return Err(blad_argumentu(
                &usage_top(prog),
                prog,
                &format!(
                    "argument cmd: invalid choice: {} (choose from 'analizuj')",
                    system::repr_napisu(arg)
                ),
            ));
        }
        return match parsuj_analizuj(prog, &argv[i + 1..]) {
            WynikAnalizuj::Polecenie(polecenie) => {
                if extras.is_empty() {
                    Ok(Ok(polecenie))
                } else {
                    Err(blad_argumentu(
                        &usage_top(prog),
                        prog,
                        &format!("unrecognized arguments: {}", extras.join(" ")),
                    ))
                }
            }
            WynikAnalizuj::Pomoc(tekst) => Ok(Err(tekst)),
            WynikAnalizuj::Blad(tekst) => Err(tekst),
            WynikAnalizuj::Nieznane(mut dodatkowe) => {
                extras.append(&mut dodatkowe);
                Err(blad_argumentu(
                    &usage_top(prog),
                    prog,
                    &format!("unrecognized arguments: {}", extras.join(" ")),
                ))
            }
        };
    }
    Err(blad_argumentu(
        &usage_top(prog),
        prog,
        "the following arguments are required: cmd",
    ))
}

pub fn main_cli<E: BladZaleznosci>(
    argv: &[String],
    prog: &str,
    zaleznosci: &mut dyn Zaleznosci<Blad = E>,
) -> Result<WynikMain, E> {
    let polecenie = match parsuj_argv(argv, prog) {
        Ok(Ok(p)) => p,
        Ok(Err(tekst)) => return Ok(WynikMain::Pomoc(tekst)),
        Err(tekst) => return Ok(WynikMain::BladArgumentow(tekst)),
    };
    let wynik = match analizuj(&polecenie.url, Some(polecenie.strony), zaleznosci) {
        Ok(v) => v,
        Err(e) if e.czy_blokada() => {
            return Ok(WynikMain::Kod {
                kod: 3,
                wyjscie: None,
                blad: Some(format!("✗ {e}")),
            });
        }
        Err(e) if e.czy_polaczenie() => {
            return Ok(WynikMain::Kod {
                kod: 1,
                wyjscie: None,
                blad: Some(format!("✗ {e}")),
            });
        }
        Err(e) => return Err(e),
    };
    let domena = wynik.get("domena").and_then(Value::as_str).unwrap_or("");
    let out_raw = polecenie
        .out
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("out/ze-strony/{}", if domena.is_empty() { "strona" } else { domena }));
    let out = system::pathlib(OsStr::new(&out_raw));
    zaleznosci.zapisz(&out.join("ze-strony.json"), &dumps(&wynik, false, false, Some(2)))?;
    zaleznosci.zapisz(&out.join("PLAN-ZE-STRONY.md"), &plan_md(&wynik).map_err(E::z_rdzenia)?)?;
    zaleznosci.zapisz(
        &out.join("aplikacja.yaml"),
        &aplikacja_yaml(&wynik).map_err(E::z_rdzenia)?,
    )?;
    zaleznosci.zapisz(
        &out.join("zgodnosc.yaml"),
        &zgodnosc_yaml(&wynik).map_err(E::z_rdzenia)?,
    )?;
    let mut tresci = Map::new();
    tresci.insert(
        "pozycje".to_owned(),
        wynik.get("pozycje").cloned().unwrap_or(Value::Null),
    );
    tresci.insert(
        "godziny".to_owned(),
        wynik
            .get("firma")
            .and_then(|f| f.get("godziny"))
            .cloned()
            .unwrap_or(Value::Null),
    );
    tresci.insert(
        "menu_strony".to_owned(),
        wynik.get("menu_strony").cloned().unwrap_or(Value::Null),
    );
    tresci.insert(
        "lokale_telefony".to_owned(),
        wynik.get("lokale_telefony").cloned().unwrap_or(Value::Null),
    );
    zaleznosci.zapisz(
        &out.join("tresci.json"),
        &dumps(&Value::Object(tresci), false, false, Some(2)),
    )?;
    let nazwa = wynik.get("nazwa").and_then(Value::as_str).unwrap_or("");
    let stron = wynik.get("stron").and_then(Value::as_i64).unwrap_or(0);
    let sygnaly = wynik
        .get("sygnaly")
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect::<Vec<_>>().join(", "))
        .unwrap_or_default();
    let sygnaly_tekst = if sygnaly.is_empty() { "brak".to_owned() } else { sygnaly };
    let mocnych = wynik.get("mocnych_funkcji").and_then(Value::as_i64).unwrap_or(0);
    let ryzyko = wynik.get("ryzyko_4_2").is_some_and(prawdziwa);
    let ryzyko_tekst = if ryzyko { " ⚠ ryzyko 4.2" } else { "" };
    let podsumowanie = zaleznosci.podsumowanie()?;
    let tekst = format!(
        "✓ {nazwa}: {stron} stron, sygnały {sygnaly_tekst}, funkcje natywne (★) {mocnych}{ryzyko_tekst} → {}/PLAN-ZE-STRONY.md · {podsumowanie}",
        out.to_string_lossy()
    );
    Ok(WynikMain::Kod {
        kod: 0,
        wyjscie: Some(tekst),
        blad: None,
    })
}

#[cfg(test)]
mod testy {
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;

    #[derive(Debug, Clone)]
    enum BladTest {
        Polaczenie(String),
        Blokada(String),
        Inne(String),
    }

    impl std::fmt::Display for BladTest {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match self {
                BladTest::Polaczenie(t) | BladTest::Blokada(t) | BladTest::Inne(t) => f.write_str(t),
            }
        }
    }

    impl BladZaleznosci for BladTest {
        fn polaczenie(tekst: String) -> Self {
            BladTest::Polaczenie(tekst)
        }
        fn z_rdzenia(blad: Blad) -> Self {
            BladTest::Inne(blad.to_string())
        }
        fn czy_polaczenie(&self) -> bool {
            matches!(self, BladTest::Polaczenie(_))
        }
        fn czy_blokada(&self) -> bool {
            matches!(self, BladTest::Blokada(_))
        }
    }

    #[derive(Default)]
    struct ZaleznosciTest {
        pobrane: HashMap<String, Result<Odpowiedz, BladTest>>,
        dzis: String,
        zapisane: Vec<(PathBuf, String)>,
        podsumowanie: String,
    }

    impl Zaleznosci for ZaleznosciTest {
        type Blad = BladTest;
        fn pobierz(&mut self, url: &str, _roboty: bool, _max_mb: Option<u32>) -> Result<Odpowiedz, BladTest> {
            self.pobrane
                .get(url)
                .cloned()
                .unwrap_or_else(|| Err(BladTest::Polaczenie(format!("brak atrapy {url}"))))
        }
        fn json_z(&mut self, _url: &str) -> Result<Option<Value>, BladTest> {
            Ok(None)
        }
        fn dzis(&mut self) -> Result<String, BladTest> {
            Ok(self.dzis.clone())
        }
        fn zapisz(&mut self, sciezka: &std::path::Path, tresc: &str) -> Result<(), BladTest> {
            self.zapisane.push((sciezka.to_path_buf(), tresc.to_owned()));
            Ok(())
        }
        fn podsumowanie(&mut self) -> Result<String, BladTest> {
            Ok(self.podsumowanie.clone())
        }
    }

    const GLOWNA: &str = r##"<!doctype html><html><head><title>Pizzeria Nova | Kraków</title>
<meta name="description" content="Pizzeria Nova ✓ Pizza neapolitańska z pieca 🍕 Rezerwuj stolik.">
<meta name="theme-color" content="#337ab7"><link rel="stylesheet" href="/style.css">
<script type="application/ld+json">{"@context":"https://schema.org","@type":"Restaurant","name":"Pizzeria Nova",
"telephone":"+48 12 345 67 89","email":"czesc@pizzerianova.pl","logo":"https://pizzerianova.pl/logo.svg",
"address":{"streetAddress":"ul. Długa 5","postalCode":"31-147","addressLocality":"Kraków"},
"openingHours":["Mo-Fr 12:00-22:00"]}</script></head>
<body><nav><a href="/menu">Menu</a><a href="/kontakt">Kontakt</a><a href="/karta">Karta stałego klienta</a>
<a href="/blog">Blog</a></nav><p>Zarezerwuj stolik albo zamów na wynos. Nasze lokale: Kazimierz, dojazd tramwajem.</p>
<a href="/polityka-prywatnosci">Polityka prywatności</a><a href="https://www.facebook.com/pizzerianova">Facebook</a>
<a href="tel:+48123456789">12 345 67 89</a><a href="mailto:rezerwacje@pizzerianova.pl?subject=x">mail</a></body></html>"##;
    const MENU: &str = r##"<html><body><h1>Menu</h1><p>Margherita 32 zł</p><p>Marinara 28 zł</p><p>Diavola 38 zł</p>
<p>Capricciosa 39 zł</p><p>Quattro formaggi 41 zł</p><p>Tiramisu 19 zł</p></body></html>"##;
    const KONTAKT: &str = r##"<html><body><h1>Kontakt</h1><a href="tel:+48123456789">12 345 67 89</a>
<a href="mailto:rezerwacje@pizzerianova.pl">rezerwacje@pizzerianova.pl</a><form><input name="x"></form></body></html>"##;

    fn atrapa_analizy() -> ZaleznosciTest {
        let mut z = ZaleznosciTest {
            dzis: "2026-10-02".to_owned(),
            podsumowanie: "zapytań 1, z pamięci 0, błędów 0".to_owned(),
            ..Default::default()
        };
        z.pobrane.insert(
            "https://pizzerianova.pl".to_owned(),
            Ok(Odpowiedz {
                kod: 200,
                tresc: GLOWNA.to_owned(),
                url: "https://pizzerianova.pl/".to_owned(),
            }),
        );
        z.pobrane.insert(
            "https://pizzerianova.pl/menu".to_owned(),
            Ok(Odpowiedz {
                kod: 200,
                tresc: MENU.to_owned(),
                url: "https://pizzerianova.pl/menu".to_owned(),
            }),
        );
        z.pobrane.insert(
            "https://pizzerianova.pl/kontakt".to_owned(),
            Ok(Odpowiedz {
                kod: 200,
                tresc: KONTAKT.to_owned(),
                url: "https://pizzerianova.pl/kontakt".to_owned(),
            }),
        );
        z.pobrane.insert(
            "https://pizzerianova.pl/karta".to_owned(),
            Err(BladTest::Blokada("robots.txt zabrania".to_owned())),
        );
        z.pobrane.insert(
            "https://pizzerianova.pl/blog".to_owned(),
            Err(BladTest::Polaczenie("timeout".to_owned())),
        );
        z.pobrane.insert(
            "https://pizzerianova.pl/polityka-prywatnosci".to_owned(),
            Ok(Odpowiedz {
                kod: 404,
                tresc: String::new(),
                url: "https://pizzerianova.pl/polityka-prywatnosci".to_owned(),
            }),
        );
        z.pobrane.insert(
            "https://pizzerianova.pl/logo.svg".to_owned(),
            Ok(Odpowiedz {
                kod: 200,
                tresc: r##"<svg><path fill="#B3261E"/><circle fill="#B3261E"/></svg>"##.to_owned(),
                url: "https://pizzerianova.pl/logo.svg".to_owned(),
            }),
        );
        z.pobrane.insert(
            "https://pizzerianova.pl/style.css".to_owned(),
            Ok(Odpowiedz {
                kod: 200,
                tresc: "body{background:#ffffff} .btn{background:#337ab7} a{color:#B3261E}".to_owned(),
                url: "https://pizzerianova.pl/style.css".to_owned(),
            }),
        );
        z
    }

    #[test]
    fn czytnik_html_parsuje_encji_skryptow_i_atrybutow() {
        let html = r##"<!doctype html><html><head><title>Nova &amp; &#66;</title>
<meta name="description" content="A &amp; B"><link rel="stylesheet" href="/a.css?x=1&amp;y=2"></head>
<body><!-- komentarz --><div id="menu"><ul class="menu"><li><a href="/menu">  Menu &amp;  więcej </a>
<ul><li><a href="/torty">Torty</a></li></ul></li></ul></div>
<script>if (a < b && c <d) {}</script><style>a{content:"<b>"}</style>
<textarea><b>&amp;</b></textarea><br><img src="/logo.svg" alt="Logo" /><form></form></></body></html>"##;
        let s = parsuj_html(html);
        assert_eq!(s.tytul, "Nova & B");
        assert_eq!(s.meta_get("description"), Some("A & B"));
        assert_eq!(
            s.link_rel_get("stylesheet").unwrap().as_slice(),
            &["/a.css?x=1&y=2".to_owned()][..]
        );
        assert_eq!(s.style, vec!["a{content:\"<b>\"}".to_owned()]);
        assert!(s.tekst.contains(&"<b>&</b>".to_owned()));
        assert!(s.tekst.contains(&"Menu &  więcej".to_owned()));
        assert_eq!(
            s.linki,
            vec![
                ("/menu".to_owned(), "Menu & więcej".to_owned()),
                ("/torty".to_owned(), "Torty".to_owned()),
            ]
        );
        assert_eq!(s.nav_poziom, vec![1, 2]);
        assert_eq!(s.obrazy, vec![("/logo.svg".to_owned(), "logo  ".to_owned())]);
        assert_eq!(s.formularze, 1);
    }

    #[test]
    fn jsonld_i_firma_z_opisami_godzin() {
        let bloki = vec![
            "nie json".to_owned(),
            json!({
                "@graph": [
                    {"@type": "WebSite", "name": "Witryna"},
                    {
                        "@type": "Restaurant",
                        "name": "Nova",
                        "telephone": "+48 12 345 67 89",
                        "logo": {"url": "https://x.pl/logo.svg"},
                        "address": [{"streetAddress": "ul. Długa 5", "postalCode": "31-147", "addressLocality": "Kraków"}],
                        "openingHoursSpecification": [
                            {"dayOfWeek": ["Mo", "Tu"], "opens": "12:00", "closes": "22:00"},
                            {"dayOfWeek": "We", "opens": "10:00", "closes": "20:00"}
                        ]
                    }
                ]
            })
            .to_string(),
        ];
        let obiekty = jsonld(&bloki);
        assert_eq!(obiekty.len(), 2);
        let firma = firma_z_jsonld(&obiekty);
        assert_eq!(firma["nazwa"], "Nova");
        assert_eq!(firma["typ"], "Restaurant");
        assert_eq!(firma["adres"], "ul. Długa 5, 31-147, Kraków");
        assert_eq!(firma["godziny"], json!(["Mo,Tu 12:00–22:00", "We 10:00–20:00"]));
        assert_eq!(firma["logo"], "https://x.pl/logo.svg");
    }

    #[test]
    fn analizuj_granice_stron_none_zero_ujemne() {
        let mut z = atrapa_analizy();
        let r = analizuj("pizzerianova.pl", Some(0), &mut z).unwrap();
        assert_eq!(r["url"], "https://pizzerianova.pl");
        assert_eq!(r["stron"], 1);
        assert_eq!(r["bledy"].as_array().unwrap().len(), 0);
        let mut z = atrapa_analizy();
        let r = analizuj("https://pizzerianova.pl", Some(-1), &mut z).unwrap();
        assert_eq!(r["stron"], 3);
        assert_eq!(r["bledy"].as_array().unwrap().len(), 2);
        let mut z = atrapa_analizy();
        let r = analizuj("https://pizzerianova.pl", None, &mut z).unwrap();
        assert_eq!(r["stron"], 3);
        assert_eq!(r["bledy"].as_array().unwrap().len(), 3);
        assert_eq!(r["marka"]["kolor"], "#B3261E");
        assert_eq!(r["pozycje"].as_array().unwrap().len(), 6);
    }

    #[test]
    fn analizuj_lapie_bledy_stron_i_przepuszcza_przerwanie() {
        let mut z = atrapa_analizy();
        z.pobrane.insert(
            "https://pizzerianova.pl".to_owned(),
            Err(BladTest::Inne("KeyboardInterrupt".to_owned())),
        );
        let blad = analizuj("https://pizzerianova.pl", Some(12), &mut z).unwrap_err();
        assert!(matches!(blad, BladTest::Inne(_)));
        let mut z = atrapa_analizy();
        z.pobrane.insert(
            "https://pizzerianova.pl/menu".to_owned(),
            Err(BladTest::Inne("KeyboardInterrupt".to_owned())),
        );
        let blad = analizuj("https://pizzerianova.pl", Some(12), &mut z).unwrap_err();
        assert!(matches!(blad, BladTest::Inne(_)));
        let mut z = atrapa_analizy();
        z.pobrane.insert(
            "https://pizzerianova.pl/menu".to_owned(),
            Ok(Odpowiedz {
                kod: 404,
                tresc: String::new(),
                url: "https://pizzerianova.pl/menu".to_owned(),
            }),
        );
        let r = analizuj("https://pizzerianova.pl", Some(12), &mut z).unwrap();
        assert_eq!(
            r["bledy"][0],
            "https://pizzerianova.pl/menu: https://pizzerianova.pl/menu: HTTP 404"
        );
    }

    #[test]
    fn cli_argparse_skroty_ujemne_wartosci_i_bledy() {
        let p = parsuj_argv(
            &[
                "analizuj".to_owned(),
                "https://x.pl".to_owned(),
                "--str".to_owned(),
                "0".to_owned(),
            ],
            "ze_strony.py",
        )
        .unwrap()
        .unwrap();
        assert_eq!(
            p,
            Polecenie {
                url: "https://x.pl".to_owned(),
                strony: 0,
                out: None
            }
        );
        let p = parsuj_argv(
            &[
                "analizuj".to_owned(),
                "https://x.pl".to_owned(),
                "--strony".to_owned(),
                "-1".to_owned(),
                "--out".to_owned(),
                "-1".to_owned(),
            ],
            "ze_strony.py",
        )
        .unwrap()
        .unwrap();
        assert_eq!(p.strony, -1);
        assert_eq!(p.out.as_deref(), Some("-1"));
        let blad = parsuj_argv(
            &[
                "analizuj".to_owned(),
                "https://x.pl".to_owned(),
                "--out".to_owned(),
                "-x".to_owned(),
            ],
            "ze_strony.py",
        )
        .unwrap_err();
        assert!(blad.contains("ze_strony.py analizuj: error: argument --out: expected one argument"));
        let blad = parsuj_argv(
            &[
                "analizuj".to_owned(),
                "https://x.pl".to_owned(),
                "--str".to_owned(),
                "-x".to_owned(),
            ],
            "ze_strony.py",
        )
        .unwrap_err();
        assert!(blad.contains("argument --strony: expected one argument"));
        let blad = parsuj_argv(
            &[
                "analizuj".to_owned(),
                "https://x.pl".to_owned(),
                "--strony=-x".to_owned(),
            ],
            "ze_strony.py",
        )
        .unwrap_err();
        assert!(blad.contains("argument --strony: invalid int value: '-x'"));
        let pomoc = parsuj_argv(&["--he".to_owned()], "ze_strony.py").unwrap().unwrap_err();
        assert!(pomoc.starts_with("usage: ze_strony.py [-h] {analizuj} ..."));
        let blad = parsuj_argv(
            &["analizuj".to_owned(), "https://x.pl".to_owned(), "--foo".to_owned()],
            "ze_strony.py",
        )
        .unwrap_err();
        assert!(blad.starts_with("usage: ze_strony.py [-h] {analizuj} ..."));
        assert!(blad.contains("unrecognized arguments: --foo"));
        assert_eq!(parsuj_int_python(" 1_0 "), Some(10));
        assert_eq!(parsuj_int_python("+5"), Some(5));
        assert_eq!(parsuj_int_python("999999999999999999999999999"), Some(i64::MAX));
    }
}
