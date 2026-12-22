//! Strona firmy: kontakt, który firma sama opublikowała, kariera, technologia i odcisk strony (do wykrywania zmian).
//!
//! Logika bez Pythona. Zależności z `lowca_lib` (HTTP, domena, kontakty, typ e-maila, odsłona adresów) przychodzą
//! przez trait `Lowca`: wiązanie PyO3 woła prawdziwy moduł `lowca_lib` leniwie, bez kopiowania jego logiki.
//! Wiązanie z Pythonem: `rust/jarvo-py/src/profiles_strona.rs`.

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use markup5ever::data::{C1_REPLACEMENTS, NAMED_ENTITIES};
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

use jarvo_fundament as fundament;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::rodzic_pathlib;
use jarvo_fundament::skrot;

/// Wzór podstron, które warto przejść ze strony głównej (jak w `PODSTRONY`).
pub const WZOR_PODSTRONY: &str = r"kontakt|contact|o-nas|onas|about|zesp[oó]ł|zespol|team|ludzie|people|kariera|career|praca|jobs|rekrutacja|impressum|firma|company|polityka-prywatno|privacy|rodo";
/// Wzór linków rekrutacyjnych (jak w `KARIERA`).
pub const WZOR_KARIERA: &str = r"kariera|career|praca|jobs|rekrutacja|dołącz|dolacz|join-us|joinus";
/// Wzór formularza kontaktowego z treścią (jak w `FORMULARZ`; w rdzeniu sprawdzany ręcznie bez lookahead).
pub const WZOR_FORMULARZ: &str = r"<form\b[^>]*>(?:(?!</form>).){0,4000}?(?:e-?mail|wiadomo|message|telefon)";
/// Wzór skryptu HTML z atrybutami i treścią (jak w `SKRYPT`).
pub const WZOR_SKRYPT: &str = r"<script\b([^>]*)>(.*?)</script\s*>";
/// Wzór fragmentu strumienia React Server Components (jak w `RSC`).
pub const WZOR_RSC: &str = r#"self\.__next_f\.push\(\[\s*\d+\s*,\s*("(?:[^"\\]|\\.)*")\s*\]\)"#;
/// Wzór klucz: wartość dla telefonu/NIP w skrypcie JS (jak w `K_TEKST`).
pub const WZOR_K_TEKST: &str =
    r#"["']?(tel|telefon|telephone|phone|phoneNumber|mobile|nip|taxID|vatID)["']?\s*:\s*["']([^"'\n]{6,40})["']"#;
/// Wzór numerów z etykietą REGON/KRS/NIP (jak w `IDENTYFIKATORY`).
pub const WZOR_IDENTYFIKATORY: &str = "\\b(?:REGON|KRS|NIP|VAT(?:[\\s-]?(?:ID|UE|EU))?|BDO|EORI|PESEL)\\b[\\s:.#№-]*(?:[A-Z]{2})?[\\d \\t\u{00a0}-]{7,20}\\d";
/// Odtęp między elementami HTML w tekście strony.
pub const ODSTEP: char = '\x1f';

/// Profile społecznościowe: nazwa i wzór adresu w HTML (kolejność jak w słowniku `SOCIAL`).
pub const SOCIAL: [(&str, &str); 6] = [
    ("linkedin", r#"linkedin\.com/(?:company|in|school)/[^"'\s<>?#]+"#),
    ("facebook", r#"facebook\.com/[^"'\s<>?#]+"#),
    ("instagram", r#"instagram\.com/[^"'\s<>?#]+"#),
    ("youtube", r#"youtube\.com/(?:@|c/|channel/|user/)[^"'\s<>?#]+"#),
    ("x", r"(?:twitter|x)\.com/[A-Za-z0-9_]{2,}"),
    ("tiktok", r#"tiktok\.com/@[^"'\s<>?#]+"#),
];

/// Sygnatury technologii w HTML: nazwa i wzór (kolejność jak w słowniku `TECH`).
pub const TECH: [(&str, &str); 41] = [
    ("WordPress", r"wp-content/|wp-includes/"),
    ("WooCommerce", r"woocommerce"),
    ("Shopify", r"cdn\.shopify\.com|myshopify\.com"),
    ("PrestaShop", r"prestashop"),
    ("Magento", r"/static/version\d+/frontend/|Magento_[A-Z]|data-mage-init"),
    ("IdoSell", r"idosell|iai-shop|/gfx/pol/"),
    ("Shoper", r"shoper\.pl|storefront-shoper"),
    ("Wix", r"wixstatic\.com|_wixCIDX|wix\.com"),
    ("Webflow", r"webflow\.(?:com|io)"),
    ("Squarespace", r"squarespace"),
    ("Joomla", r"/media/jui/|joomla"),
    ("Drupal", r"drupal-settings-json|/sites/default/files"),
    ("Next.js", r"/_next/static"),
    ("Nuxt", r"/_nuxt/"),
    ("Astro", r"/_astro/"),
    ("Google Analytics 4", r"gtag/js\?id=G-"),
    ("Google Tag Manager", r"googletagmanager\.com/gtm\.js"),
    ("Google Ads", r"gtag/js\?id=AW-|googleadservices"),
    ("Meta Pixel", r#"connect\.facebook\.net/[^"']*/fbevents\.js|fbq\("#),
    ("TikTok Pixel", r"analytics\.tiktok\.com"),
    ("LinkedIn Insight", r"snap\.licdn\.com"),
    ("Hotjar", r"static\.hotjar\.com"),
    ("Microsoft Clarity", r"clarity\.ms"),
    ("HubSpot", r"js\.hs-scripts\.com|hs-analytics"),
    ("SALESmanago", r"salesmanago"),
    ("GetResponse", r"getresponse"),
    ("Mailchimp", r"chimpstatic\.com|list-manage\.com"),
    ("FreshMail", r"freshmail"),
    ("Tidio", r"tidio"),
    ("LiveChat", r"livechatinc\.com"),
    ("Smartsupp", r"smartsupp"),
    ("Intercom", r"intercom(?:cdn)?\.(?:io|com)"),
    ("Cookiebot", r"cookiebot"),
    ("CookieYes", r"cookieyes"),
    ("Booksy", r"booksy\.com"),
    ("Calendly", r"calendly\.com"),
    ("Przelewy24", r"przelewy24"),
    ("PayU", r"secure\.payu|payu\.com"),
    ("Stripe", r"js\.stripe\.com"),
    ("Tpay", r"tpay\.com"),
    ("reCAPTCHA", r"google\.com/recaptcha"),
];

/// Klucze telefonu w danych ukrytych (po usunięciu `-`, `_` i spacji, małymi literami).
pub const K_TEL: [&str; 9] = [
    "tel",
    "telefon",
    "telephone",
    "phone",
    "phonenumber",
    "mobile",
    "mobilephone",
    "komorka",
    "numertelefonu",
];
/// Klucze NIP w danych ukrytych.
pub const K_NIP: [&str; 6] = ["nip", "taxid", "vatid", "vat", "vatnumber", "taxnumber"];
/// Typy schema.org, które nie są firmą.
pub const TYPY_NIE_FIRMA: [&str; 18] = [
    "person",
    "website",
    "webpage",
    "breadcrumblist",
    "listitem",
    "imageobject",
    "searchaction",
    "sitenavigationelement",
    "article",
    "blogposting",
    "faqpage",
    "question",
    "answer",
    "offer",
    "product",
    "review",
    "rating",
    "aggregaterating",
];
/// Elementy blokowe: nowa linia w tekście.
pub const BLOKI: [&str; 12] = [
    "br", "p", "div", "li", "tr", "h1", "h2", "h3", "h4", "section", "footer", "address",
];
/// Elementy liniowe: odtęp między elementami.
pub const INLINE: [&str; 12] = [
    "a", "td", "th", "button", "label", "h5", "h6", "header", "ul", "ol", "dd", "dt",
];

type Wzory = Vec<(&'static str, Regex)>;

fn regex(wzor: &str) -> Regex {
    Regex::new(wzor).expect("poprawny wzór")
}

fn regex_ci(wzor: &str) -> Regex {
    RegexBuilder::new(wzor)
        .case_insensitive(true)
        .build()
        .expect("poprawny wzór")
}

fn regex_ds(wzor: &str) -> Regex {
    RegexBuilder::new(wzor)
        .case_insensitive(true)
        .dot_matches_new_line(true)
        .build()
        .expect("poprawny wzór")
}

static PODSTRONY: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_PODSTRONY));
static KARIERA: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_KARIERA));
static FORM_OTW: LazyLock<Regex> = LazyLock::new(|| regex_ds(r"<form\b[^>]*>"));
static FORM_SLOWO: LazyLock<Regex> = LazyLock::new(|| regex_ci(r"e-?mail|wiadomo|message|telefon"));
static FORM_ZAMKNIECIE: LazyLock<Regex> = LazyLock::new(|| regex_ci(r"</form>"));
static SKRYPT: LazyLock<Regex> = LazyLock::new(|| regex_ds(WZOR_SKRYPT));
static RSC: LazyLock<Regex> = LazyLock::new(|| regex(WZOR_RSC));
static LDJSON: LazyLock<Regex> = LazyLock::new(|| regex_ci(r"application/ld\+json"));
static NEXT_ID: LazyLock<Regex> = LazyLock::new(|| regex(r#"id=["']?__NEXT_DATA__"#));
static NUXT_ID: LazyLock<Regex> = LazyLock::new(|| regex(r#"id=["']?__NUXT_DATA__"#));
static NUXT_WIN: LazyLock<Regex> = LazyLock::new(|| regex(r"^window\.__NUXT__\s*="));
static CDATA: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?://\s*)?<!\[CDATA\[|(?://\s*)?\]\]>$"));
static K_TEKST: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_K_TEKST));
static TEL_UKRYTY: LazyLock<Regex> = LazyLock::new(|| regex(r"tel:([+\d\s().-]{9,20})"));
static IDENTYFIKATORY: LazyLock<Regex> = LazyLock::new(|| regex_ci(WZOR_IDENTYFIKATORY));
static NIP_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"NIP[:\s]*([\d\s-]{10,16})"));
static EXT_RE: LazyLock<Regex> = LazyLock::new(|| regex(r"(?i)\.(pdf|jpe?g|png|zip|docx?)$"));
static SPACJE: LazyLock<Regex> = LazyLock::new(|| regex(r"\s+"));
static CYFRY: LazyLock<Regex> = LazyLock::new(|| regex(r"\d+"));
static SOCIAL_RE: LazyLock<Wzory> = LazyLock::new(|| SOCIAL.iter().map(|(n, w)| (*n, regex_ci(w))).collect());
static TECH_RE: LazyLock<Wzory> = LazyLock::new(|| TECH.iter().map(|(n, w)| (*n, regex_ci(w))).collect());

/// Błąd wywołania zależności `lowca_lib` z rozróżnieniem wyjątków Pythona.
#[derive(Debug)]
pub enum BladLowcy {
    /// `ConnectionError` z `lowca_lib.http`.
    Polaczenie(String),
    /// `lowca_lib.Blokada` z `lowca_lib.http`.
    Blokada(String),
    /// Inny wyjątek Pythona zapamiętany w wiązaniu.
    Python,
}

/// Błąd modułu strony z rodzajem wyjątku Pythona.
#[derive(Debug)]
pub enum BladStrony {
    /// Błąd wspólnego rdzenia (OSError, UnicodeDecodeError, JSONDecodeError…).
    Rdzen(Blad),
    /// `ConnectionError`: błąd transportu albo odpowiedź inna niż 200.
    Polaczenie(String),
    /// `lowca_lib.Blokada`: odmowa albo ochrona antybotowa.
    Blokada(String),
    /// Wyjątek Pythona zależności zapamiętany w wiązaniu.
    Python,
    /// Przerwanie sygnałem (Ctrl+C).
    Przerwanie(io::Error),
}

impl From<Blad> for BladStrony {
    fn from(blad: Blad) -> Self {
        BladStrony::Rdzen(blad)
    }
}

impl From<BladLowcy> for BladStrony {
    fn from(blad: BladLowcy) -> Self {
        match blad {
            BladLowcy::Polaczenie(e) => BladStrony::Polaczenie(e),
            BladLowcy::Blokada(e) => BladStrony::Blokada(e),
            BladLowcy::Python => BladStrony::Python,
        }
    }
}

/// Zależności z `lowca_lib` wołane przez rdzeń; wiązanie kieruje je do prawdziwego modułu.
pub trait Lowca {
    /// `http(url, pamiec_h=..., naglowki=...)`: (kod, treść) albo wyjątek.
    fn http(&self, url: &str, pamiec_h: i64, naglowki: Option<&[(&str, &str)]>) -> Result<(i64, String), BladLowcy>;
    /// `domena(url)`.
    fn domena(&self, url: &str) -> Result<String, BladLowcy>;
    /// `UA`.
    fn ua(&self) -> Result<String, BladLowcy>;
    /// `emaile(tekst)`.
    fn emaile(&self, tekst: &str) -> Result<Vec<String>, BladLowcy>;
    /// `telefony(tekst)`.
    fn telefony(&self, tekst: &str) -> Result<Vec<String>, BladLowcy>;
    /// `nip(tekst)`.
    fn nip(&self, tekst: &str) -> Result<Option<String>, BladLowcy>;
    /// `typ_emaila(email)`.
    fn typ_emaila(&self, email: &str) -> Result<String, BladLowcy>;
    /// `odslon(tekst)`.
    fn odslon(&self, tekst: &str) -> Result<String, BladLowcy>;
}

/// Wyjście tekstowe CLI (print w wiązaniu, bufor w testach rdzenia).
pub trait Wyjscie {
    /// Jedna linia: stdout albo stderr.
    fn linia(&self, blad: bool, tekst: &str) -> Result<(), BladStrony>;
}

/// Wynik `main` jak w argparse: kod, tekst pomocy albo błąd argumentów.
#[derive(Debug)]
pub enum WynikMain {
    Kod(i32),
    Pomoc(String),
    BladArgumentow(String),
}

/// Pomoc główna CLI (`strona.py --help`), z `{prog}` do podmiany.
pub const POMOC_TOP: &str = r#"usage: {prog} [-h] {kontakt,zmiana} ...

Strona firmy: kontakt, który firma sama opublikowała, kariera, technologia i odcisk strony (do wykrywania zmian).

    strona.py kontakt https://firma.pl [--max-stron 8] [--json]
    strona.py zmiana https://firma.pl --baza out/leady/<projekt>/strony.json     # czy strona zmieniła się od ostatniego razu
    strona.py kontakt https://firma.pl/kontakt --z-html strony/firma.html --json  # strona już przeczytana przez ostrozna.py

Tylko domena firmy: strona główna + podstrony kontakt / o nas / zespół / kariera / impressum / polityka prywatności.
Szanuje `robots.txt`, przedstawia się uczciwie (User-Agent jarvo-lowca), odmowa albo ochrona antybotowa = blokada.
Po blokadzie ochrony jedna strona może przyjść z zapasowej przeglądarki (skill `ostrozna-przegladarka`:
`ostrozna.py <url> --html -o plik.html`, robots.txt sprawdzony tam): `--z-html plik.html` analizuje tylko ją, bez sieci
i bez podstron, a wynik ma `"odczyt": "camoufox"`.
Każdy e-mail i telefon ma adres strony, na której jest opublikowany, i krótki kontekst (np. „Anna Nowak, dyrektor
sprzedaży”). Adresów nie zgadujemy. Typ e-maila: ogolny (biuro@), rolowy (sprzedaz@), osobowy (imię, skrzynka darmowa).

Dane ukryte w HTML: strona często ma w pierwszym HTML więcej, niż pokazuje (schema.org JSON-LD, `__NEXT_DATA__`,
dane Nuxt, strumień React Server Components). Skrypt czyta je bez przeglądarki: nazwa i adres firmy, telefon, e-mail,
NIP, profile społecznościowe. Każda taka wartość ma pole `skad` (json-ld | next-data | nuxt | rsc) i adres strony.

positional arguments:
  {kontakt,zmiana}

options:
  -h, --help        show this help message and exit
"#;

/// Pomoc podkomendy `kontakt`, z `{prog}` i `{wciecie}` do podmiany.
pub const POMOC_KONTAKT: &str = r#"usage: {prog} kontakt [-h] [--max-stron MAX_STRON] [--json] [--z-html PLIK]
{wciecie}url

positional arguments:
  url

options:
  -h, --help            show this help message and exit
  --max-stron MAX_STRON
  --json
  --z-html PLIK         HTML tej strony z ostrozna.py --html (bez sieci, bez
                        podstron)
"#;

/// Pomoc podkomendy `zmiana`, z `{prog}` do podmiany.
pub const POMOC_ZMIANA: &str = r#"usage: {prog} zmiana [-h] --baza BAZA url

positional arguments:
  url

options:
  -h, --help   show this help message and exit
  --baza BAZA  JSON: domena → odcisk z poprzedniego przebiegu (tworzony przy
               pierwszym)
"#;

fn podstaw_prog(szablon: &str, prog: &str) -> String {
    let wciecie = " ".repeat(7 + prog.chars().count() + " kontakt ".len());
    szablon.replace("{prog}", prog).replace("{wciecie}", &wciecie)
}

fn usage(szablon: &str, prog: &str) -> String {
    let pelny = podstaw_prog(szablon, prog);
    pelny.split_once("\n\n").map_or(pelny.clone(), |(u, _)| u.to_owned())
}

fn blad_argumentu(szablon: &str, prog: &str, komenda: Option<&str>, tekst: &str) -> String {
    let uzycie = usage(szablon, prog);
    let przedrostek = match komenda {
        Some(k) => format!("{prog} {k}"),
        None => prog.to_owned(),
    };
    format!("{uzycie}\n{przedrostek}: error: {tekst}\n")
}

fn brak_wartosci(prog: &str, szablon: &str, komenda: &str, opcja: &str) -> String {
    blad_argumentu(
        szablon,
        prog,
        Some(komenda),
        &format!("argument {opcja}: expected one argument"),
    )
}

fn sprawdz_przerwanie(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladStrony> {
    przerwanie().map_err(BladStrony::Przerwanie)
}

// ------------------------------------------------------------------ HTML i encje

fn encja(nazwa: &str) -> Option<(char, Option<char>)> {
    let &(pierwszy, drugi) = NAMED_ENTITIES.get(nazwa)?;
    if pierwszy == 0 {
        return None;
    }
    let pierwszy = char::from_u32(pierwszy)?;
    let drugi = if drugi == 0 { None } else { char::from_u32(drugi) };
    Some((pierwszy, drugi))
}

fn znak_z_kodu(num: u32) -> String {
    if num == 0x00 {
        return "\u{fffd}".to_owned();
    }
    if num == 0x0d {
        return "\r".to_owned();
    }
    if (0x80..=0x9f).contains(&num) {
        return match C1_REPLACEMENTS[(num - 0x80) as usize] {
            Some(c) => c.to_string(),
            None => char::from_u32(num)
                .map(|c| c.to_string())
                .unwrap_or_else(|| "\u{fffd}".to_owned()),
        };
    }
    if (0xd800..=0xdfff).contains(&num) || num > 0x10ffff {
        return "\u{fffd}".to_owned();
    }
    let niedozwolony = (0x1..=0x8).contains(&num)
        || num == 0x0b
        || (0x0e..=0x1f).contains(&num)
        || num == 0x7f
        || (0xfdd0..=0xfdef).contains(&num)
        || (num & 0xfffe) == 0xfffe;
    if niedozwolony {
        return String::new();
    }
    char::from_u32(num)
        .map(|c| c.to_string())
        .unwrap_or_else(|| "\u{fffd}".to_owned())
}

fn liczba_z_cyfr(cyfry: &str, szesnastkowo: bool) -> Option<u32> {
    let wartosc = u64::from_str_radix(cyfry, if szesnastkowo { 16 } else { 10 }).ok()?;
    Some(u32::try_from(wartosc).unwrap_or(u32::MAX))
}

fn dopasuj_charref(tekst: &str, start: usize) -> Option<(usize, String)> {
    let reszta = &tekst[start + 1..];
    let b = reszta.as_bytes();
    if b.first() == Some(&b'#') {
        let mut i = 1;
        let szesnastkowo = matches!(b.get(i), Some(b'x' | b'X'));
        if szesnastkowo {
            i += 1;
        }
        let cyfry_start = i;
        while i < b.len() {
            let c = b[i];
            let ok = if szesnastkowo {
                c.is_ascii_hexdigit()
            } else {
                c.is_ascii_digit()
            };
            if !ok {
                break;
            }
            i += 1;
        }
        if i == cyfry_start {
            return None;
        }
        let cyfry = &reszta[cyfry_start..i];
        if b.get(i) == Some(&b';') {
            i += 1;
        }
        let num = liczba_z_cyfr(cyfry, szesnastkowo).unwrap_or(u32::MAX);
        return Some((1 + i, znak_z_kodu(num)));
    }
    let mut i = 0;
    let mut znakow = 0;
    while i < b.len() && znakow < 32 {
        let ch = reszta[i..].chars().next()?;
        if matches!(ch, '\t' | '\n' | '\x0c' | ' ' | '<' | '&' | '#' | ';') {
            break;
        }
        i += ch.len_utf8();
        znakow += 1;
    }
    if znakow == 0 {
        return None;
    }
    if b.get(i) == Some(&b';') {
        i += 1;
    }
    let grupa = &reszta[..i];
    if let Some((pierwszy, drugi)) = encja(grupa) {
        let mut wartosc = String::new();
        wartosc.push(pierwszy);
        if let Some(c) = drugi {
            wartosc.push(c);
        }
        return Some((1 + i, wartosc));
    }
    let znaki: Vec<char> = grupa.chars().collect();
    for x in (2..znaki.len()).rev() {
        let prefiks: String = znaki[..x].iter().collect();
        if let Some((pierwszy, drugi)) = encja(&prefiks) {
            let mut wartosc = String::new();
            wartosc.push(pierwszy);
            if let Some(c) = drugi {
                wartosc.push(c);
            }
            wartosc.extend(znaki[x..].iter().copied());
            return Some((1 + i, wartosc));
        }
    }
    Some((1 + i, format!("&{grupa}")))
}

/// `html.unescape`: pełna tabela encji HTML5 z `markup5ever` i reguły odwołań liczbowych Pythona.
pub fn html_unescape(tekst: &str) -> String {
    if !tekst.contains('&') {
        return tekst.to_owned();
    }
    let mut wyjscie = String::with_capacity(tekst.len());
    let mut i = 0;
    while i < tekst.len() {
        if tekst.as_bytes()[i] != b'&' {
            let ch = tekst[i..].chars().next().unwrap();
            wyjscie.push(ch);
            i += ch.len_utf8();
            continue;
        }
        if let Some((zuzyte, zamiana)) = dopasuj_charref(tekst, i) {
            wyjscie.push_str(&zamiana);
            i += zuzyte;
        } else {
            wyjscie.push('&');
            i += 1;
        }
    }
    wyjscie
}

fn czy_spacja_html(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | b'\r' | 0x0c | b' ')
}

/// Zdarzenie parsera HTML jak wywołania `HTMLParser`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Zdarzenie {
    Start {
        tag: String,
        atrybuty: Vec<(String, Option<String>)>,
        samozamykajacy: bool,
    },
    End(String),
    Data(String),
}

enum WynikStart {
    Tag {
        koniec: usize,
        tag: String,
        atrybuty: Vec<(String, Option<String>)>,
        samozamykajacy: bool,
    },
    Tekst {
        koniec: usize,
        tekst: String,
    },
}

/// Parser HTML przyrostowy jak `html.parser.HTMLParser(convert_charrefs=True)`.
#[derive(Debug, Clone, Default)]
pub struct ParserHtml {
    bufor: String,
    cdata: Option<(String, bool)>,
}

impl ParserHtml {
    pub fn nowy() -> Self {
        Self::default()
    }

    pub fn reset(&mut self) {
        self.bufor.clear();
        self.cdata = None;
    }

    pub fn zamknij(&mut self) -> Vec<Zdarzenie> {
        self.zdarzenia("", true)
    }

    pub fn zdarzenia(&mut self, dane: &str, koniec: bool) -> Vec<Zdarzenie> {
        self.bufor.push_str(dane);
        let mut wyjscie = Vec::new();
        let mut cdata = self.cdata.clone();
        let mut pos = 0usize;
        let len = self.bufor.len();
        while pos < len {
            if let Some((tag, escapable)) = cdata.clone() {
                let znaleziono = if tag == "plaintext" {
                    None
                } else {
                    znajdz_koniec_cdata(&self.bufor, pos, &tag)
                };
                if let Some(j) = znaleziono {
                    if j > pos {
                        let tekst = &self.bufor[pos..j];
                        wyjscie.push(Zdarzenie::Data(if escapable {
                            html_unescape(tekst)
                        } else {
                            tekst.to_owned()
                        }));
                    }
                    if let Some(off) = self.bufor[j..].find('>') {
                        let gt = j + off;
                        let nazwa = nazwa_endtagu(&self.bufor, j, gt);
                        wyjscie.push(Zdarzenie::End(nazwa));
                        cdata = None;
                        pos = gt + 1;
                    } else if koniec {
                        pos = len;
                        cdata = None;
                    } else {
                        pos = j;
                        break;
                    }
                } else if koniec {
                    if pos < len {
                        let tekst = &self.bufor[pos..len];
                        wyjscie.push(Zdarzenie::Data(if escapable {
                            html_unescape(tekst)
                        } else {
                            tekst.to_owned()
                        }));
                    }
                    pos = len;
                } else {
                    break;
                }
                continue;
            }
            let reszta = &self.bufor[pos..];
            let Some(lt) = reszta.find('<') else {
                if koniec || !czekaj_na_encje(reszta) {
                    if !reszta.is_empty() {
                        wyjscie.push(Zdarzenie::Data(html_unescape(reszta)));
                    }
                    pos = len;
                }
                break;
            };
            let j = pos + lt;
            if j > pos {
                wyjscie.push(Zdarzenie::Data(html_unescape(&self.bufor[pos..j])));
            }
            pos = j;
            let reszta = &self.bufor[pos..];
            if reszta.starts_with("<!--") {
                match znajdz_koniec_komentarza(&self.bufor, pos) {
                    Some(end) => pos = end,
                    None => {
                        if koniec {
                            pos = len;
                        }
                        break;
                    }
                }
            } else if reszta.starts_with("<![CDATA[") {
                match self.bufor[pos + 9..].find("]]>") {
                    Some(off) => pos = pos + 9 + off + 3,
                    None => {
                        if koniec {
                            pos = len;
                        }
                        break;
                    }
                }
            } else if reszta.len() >= 9 && reszta.as_bytes()[..9].eq_ignore_ascii_case(b"<!doctype") {
                match self.bufor[pos + 9..].find('>') {
                    Some(off) => pos = pos + 9 + off + 1,
                    None => {
                        if koniec {
                            pos = len;
                        }
                        break;
                    }
                }
            } else if reszta.starts_with("<!") || reszta.starts_with("<?") {
                match self.bufor[pos + 2..].find('>') {
                    Some(off) => pos = pos + 2 + off + 1,
                    None => {
                        if koniec {
                            pos = len;
                        }
                        break;
                    }
                }
            } else if reszta.starts_with("</") {
                if reszta.len() >= 3 && reszta.as_bytes()[2].is_ascii_alphabetic() {
                    match self.bufor[pos + 2..].find('>') {
                        Some(off) => {
                            let gt = pos + 2 + off;
                            let nazwa = nazwa_endtagu(&self.bufor, pos, gt);
                            wyjscie.push(Zdarzenie::End(nazwa));
                            pos = gt + 1;
                        }
                        None => {
                            if koniec {
                                pos = len;
                            }
                            break;
                        }
                    }
                } else if reszta.starts_with("</>") {
                    pos += 3;
                } else {
                    match self.bufor[pos + 2..].find('>') {
                        Some(off) => pos = pos + 2 + off + 1,
                        None => {
                            if koniec {
                                pos = len;
                            }
                            break;
                        }
                    }
                }
            } else if reszta.len() >= 2 && reszta.as_bytes()[1].is_ascii_alphabetic() {
                match parsuj_starttag(&self.bufor, pos) {
                    Some(WynikStart::Tag {
                        koniec: endpos,
                        tag,
                        atrybuty,
                        samozamykajacy,
                    }) => {
                        wyjscie.push(Zdarzenie::Start {
                            tag: tag.clone(),
                            atrybuty,
                            samozamykajacy,
                        });
                        if !samozamykajacy && let Some(escapable) = cdata_dla(&tag) {
                            cdata = Some((tag, escapable));
                        }
                        pos = endpos;
                    }
                    Some(WynikStart::Tekst { koniec: endpos, tekst }) => {
                        wyjscie.push(Zdarzenie::Data(tekst));
                        pos = endpos;
                    }
                    None => {
                        if koniec {
                            pos = len;
                        }
                        break;
                    }
                }
            } else if pos + 1 < len || koniec {
                wyjscie.push(Zdarzenie::Data("<".to_owned()));
                pos += 1;
            } else {
                break;
            }
        }
        self.cdata = cdata;
        if pos > 0 {
            self.bufor.drain(..pos);
        }
        wyjscie
    }
}

fn cdata_dla(tag: &str) -> Option<bool> {
    match tag {
        "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext" => Some(false),
        "title" | "textarea" => Some(true),
        _ => None,
    }
}

fn nazwa_endtagu(bufor: &str, start: usize, gt: usize) -> String {
    let b = bufor.as_bytes();
    let mut i = start + 2;
    while i < gt && !czy_spacja_html(b[i]) && b[i] != b'/' && b[i] != b'>' {
        i += 1;
    }
    bufor[start + 2..i].to_lowercase()
}

fn znajdz_koniec_cdata(bufor: &str, pos: usize, tag: &str) -> Option<usize> {
    let b = bufor.as_bytes();
    let tb = tag.as_bytes();
    let mut i = pos;
    while let Some(off) = bufor[i..].find('<') {
        let j = i + off;
        if j + 1 < b.len()
            && b[j + 1] == b'/'
            && j + 2 + tb.len() < b.len()
            && b[j + 2..j + 2 + tb.len()].eq_ignore_ascii_case(tb)
            && matches!(b[j + 2 + tb.len()], b'\t' | b'\n' | b'\r' | 0x0c | b' ' | b'/' | b'>')
        {
            return Some(j);
        }
        i = j + 1;
        if i >= b.len() {
            break;
        }
    }
    None
}

fn czekaj_na_encje(reszta: &str) -> bool {
    let mut poczatek = reszta.len().saturating_sub(34);
    while !reszta.is_char_boundary(poczatek) {
        poczatek -= 1;
    }
    let Some(amp) = reszta[poczatek..].rfind('&') else {
        return false;
    };
    let od = &reszta[poczatek + amp..];
    !od.chars().any(|c| matches!(c, '\t' | '\n' | '\r' | '\x0c' | ' ' | ';'))
}

fn znajdz_koniec_komentarza(bufor: &str, pos: usize) -> Option<usize> {
    let b = bufor.as_bytes();
    let mut i = pos + 4;
    while i + 2 < b.len() {
        if b[i] == b'-' && b[i + 1] == b'-' {
            if b[i + 2] == b'>' {
                return Some(i + 3);
            }
            if b[i + 2] == b'!' && i + 3 < b.len() && b[i + 3] == b'>' {
                return Some(i + 4);
            }
        }
        i += 1;
    }
    bufor[pos + 4..].find('>').map(|off| pos + 4 + off + 1)
}

fn parsuj_starttag(bufor: &str, pos: usize) -> Option<WynikStart> {
    let b = bufor.as_bytes();
    let len = b.len();
    let mut i = pos + 1;
    if i >= len || !b[i].is_ascii_alphabetic() {
        return None;
    }
    let nazwa_start = i;
    i += 1;
    while i < len && !czy_spacja_html(b[i]) && b[i] != b'/' && b[i] != b'>' {
        i += 1;
    }
    let tag = bufor[nazwa_start..i].to_lowercase();
    let mut atrybuty: Vec<(String, Option<String>)> = Vec::new();
    loop {
        while i < len {
            let c = b[i];
            if czy_spacja_html(c) || (c == b'/' && b.get(i + 1) != Some(&b'>')) {
                i += 1;
            } else {
                break;
            }
        }
        if i >= len {
            return None;
        }
        let c = b[i];
        if c == b'>' {
            return Some(WynikStart::Tag {
                koniec: i + 1,
                tag,
                atrybuty,
                samozamykajacy: false,
            });
        }
        if c == b'/' && b.get(i + 1) == Some(&b'>') {
            return Some(WynikStart::Tag {
                koniec: i + 2,
                tag,
                atrybuty,
                samozamykajacy: true,
            });
        }
        if c == b'=' {
            let gt = bufor[i..].find('>')?;
            let koniec = i + gt + 1;
            return Some(WynikStart::Tekst {
                koniec,
                tekst: bufor[pos..koniec].to_owned(),
            });
        }
        let attr_start = i;
        while i < len {
            let c = b[i];
            if czy_spacja_html(c) || matches!(c, b'/' | b'>' | b'=') {
                break;
            }
            i += 1;
        }
        let nazwa = bufor[attr_start..i].to_lowercase();
        while i < len && czy_spacja_html(b[i]) {
            i += 1;
        }
        let mut wartosc: Option<String> = None;
        if i < len && b[i] == b'=' {
            i += 1;
            while i < len && czy_spacja_html(b[i]) {
                i += 1;
            }
            if i >= len {
                return None;
            }
            let q = b[i];
            if q == b'\'' || q == b'"' {
                i += 1;
                let val_start = i;
                let mut znaleziono = false;
                while i < len {
                    if b[i] == q {
                        znaleziono = true;
                        break;
                    }
                    i += 1;
                }
                if !znaleziono {
                    return None;
                }
                let raw = &bufor[val_start..i];
                i += 1;
                wartosc = Some(html_unescape(raw));
            } else {
                let val_start = i;
                while i < len {
                    let c = b[i];
                    if c == b'>' || czy_spacja_html(c) {
                        break;
                    }
                    i += 1;
                }
                let raw = &bufor[val_start..i];
                wartosc = Some(html_unescape(raw));
            }
        }
        atrybuty.push((nazwa, wartosc));
        if i >= len {
            return None;
        }
    }
}

/// Stan czytnika strony (jak klasa `Czytnik` w Pythonie).
#[derive(Debug, Clone, Default)]
pub struct Czytnik {
    pub linki: Vec<(String, String)>,
    pub tekst: Vec<String>,
    pomin: usize,
    href: Option<String>,
    atekst: Vec<String>,
    pub tytul: String,
    w_tytule: bool,
    pub opis: String,
}

impl Czytnik {
    pub fn nowy() -> Self {
        Self::default()
    }

    pub fn handle_starttag(&mut self, tag: &str, attrs: &[(String, Option<String>)]) {
        let mut href: Option<&str> = None;
        let mut name: Option<&str> = None;
        let mut content: Option<&str> = None;
        for (k, v) in attrs {
            match k.as_str() {
                "href" => href = v.as_deref(),
                "name" => name = v.as_deref(),
                "content" => content = v.as_deref(),
                _ => {}
            }
        }
        if matches!(tag, "script" | "style" | "noscript" | "svg") {
            self.pomin += 1;
        } else if tag == "a" && href.is_some_and(|h| !h.is_empty()) {
            self.href = href.map(str::to_owned);
            self.atekst.clear();
        } else if tag == "title" {
            self.w_tytule = true;
        } else if tag == "meta" && name.unwrap_or("").to_lowercase() == "description" {
            self.opis = content.unwrap_or("").to_owned();
        }
        if BLOKI.contains(&tag) {
            self.tekst.push("\n".to_owned());
        } else if INLINE.contains(&tag) {
            self.tekst.push(ODSTEP.to_string());
        }
    }

    pub fn handle_endtag(&mut self, tag: &str) {
        if BLOKI.contains(&tag) || INLINE.contains(&tag) {
            self.tekst.push(ODSTEP.to_string());
        }
        if matches!(tag, "script" | "style" | "noscript" | "svg") {
            self.pomin = self.pomin.saturating_sub(1);
        } else if tag == "a" && self.href.is_some() {
            let href = self.href.take().unwrap_or_default();
            self.linki.push((href, self.atekst.join(" ").trim().to_owned()));
        } else if tag == "title" {
            self.w_tytule = false;
        }
    }

    pub fn handle_data(&mut self, data: &str) {
        if self.pomin > 0 {
            return;
        }
        if self.w_tytule {
            self.tytul.push_str(data);
        }
        self.tekst.push(data.to_owned());
        if self.href.is_some() {
            self.atekst.push(data.trim().to_owned());
        }
    }

    pub fn zastosuj(&mut self, zdarzenie: &Zdarzenie) {
        match zdarzenie {
            Zdarzenie::Start {
                tag,
                atrybuty,
                samozamykajacy,
            } => {
                self.handle_starttag(tag, atrybuty);
                if *samozamykajacy {
                    self.handle_endtag(tag);
                }
            }
            Zdarzenie::End(tag) => self.handle_endtag(tag),
            Zdarzenie::Data(dane) => self.handle_data(dane),
        }
    }

    pub fn feed(&mut self, dane: &str) {
        let mut parser = ParserHtml::nowy();
        for zdarzenie in parser.zdarzenia(dane, false) {
            self.zastosuj(&zdarzenie);
        }
    }
}

// ------------------------------------------------------------------ adresy i robots.txt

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

fn normalize_path(path: &str) -> String {
    let (sciezka, zapytanie) = match path.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (path, None),
    };
    let normalna = normalizuj_czesc(sciezka);
    match zapytanie {
        Some(q) => {
            let mut wynik = normalna;
            wynik.push('?');
            let mut biezaca = String::new();
            for ch in q.chars() {
                if ch == '=' || ch == '&' {
                    if !biezaca.is_empty() {
                        wynik.push_str(&normalizuj_czesc(&biezaca));
                        biezaca.clear();
                    }
                    wynik.push(ch);
                } else {
                    biezaca.push(ch);
                }
            }
            if !biezaca.is_empty() {
                wynik.push_str(&normalizuj_czesc(&biezaca));
            }
            wynik
        }
        None => normalna,
    }
}

fn normalizuj_czesc(tekst: &str) -> String {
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
    let mut wynik = String::with_capacity(dane.len());
    for bajt in dane {
        let bezpieczny = bajt.is_ascii_alphanumeric() || matches!(bajt, b'_' | b'.' | b'-' | b'~' | b'/');
        if bezpieczny {
            wynik.push(char::from(bajt));
        } else {
            wynik.push_str(&format!("%{bajt:02X}"));
        }
    }
    wynik
}

#[derive(Debug, Clone, Default)]
struct WpisRobotow {
    useragents: Vec<String>,
    rules: Vec<(String, bool)>,
    delay: Option<i64>,
    req_rate: Option<(i64, i64)>,
}

impl WpisRobotow {
    fn applies_to(&self, useragent: &str) -> bool {
        let ua = useragent.split('/').next().unwrap_or("").to_lowercase();
        for agent in &self.useragents {
            if agent == "*" {
                return true;
            }
            if ua.contains(&agent.to_lowercase()) {
                return true;
            }
        }
        false
    }

    fn allowance(&self, filename: &str) -> bool {
        for (path, allowance) in &self.rules {
            if path == "*" || filename.starts_with(path) {
                return *allowance;
            }
        }
        true
    }

    fn napis(&self) -> String {
        let mut linie: Vec<String> = Vec::new();
        for agent in &self.useragents {
            linie.push(format!("User-agent: {agent}"));
        }
        if let Some(delay) = self.delay {
            linie.push(format!("Crawl-delay: {delay}"));
        }
        if let Some((requests, seconds)) = self.req_rate {
            linie.push(format!("Request-rate: {requests}/{seconds}"));
        }
        for (path, allowance) in &self.rules {
            linie.push(format!("{}: {path}", if *allowance { "Allow" } else { "Disallow" }));
        }
        linie.join("\n")
    }
}

/// Reguły `robots.txt` jak `urllib.robotparser.RobotFileParser`, bez Pythona.
#[derive(Debug, Clone, Default)]
pub struct Robots {
    entries: Vec<WpisRobotow>,
    default_entry: Option<WpisRobotow>,
    sitemaps: Vec<String>,
    disallow_all: bool,
    allow_all: bool,
    last_checked: f64,
    url: String,
    host: String,
    path: String,
}

impl Robots {
    pub fn nowy() -> Self {
        Self::default()
    }

    pub fn ustaw_url(&mut self, url: &str) {
        let czesci = urlsplit(url);
        self.url = url.to_owned();
        self.host = czesci.netloc;
        self.path = czesci.path;
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn host(&self) -> &str {
        &self.host
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn disallow_all(&self) -> bool {
        self.disallow_all
    }

    pub fn allow_all(&self) -> bool {
        self.allow_all
    }

    pub fn last_checked(&self) -> f64 {
        self.last_checked
    }

    pub fn sitemaps(&self) -> &[String] {
        &self.sitemaps
    }

    pub fn modified(&mut self) {
        self.last_checked = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
    }

    pub fn mtime(&self) -> f64 {
        self.last_checked
    }

    pub fn parsuj_linie<'a>(&mut self, linie: impl IntoIterator<Item = &'a str>) {
        self.modified();
        let mut state = 0u8;
        let mut entry = WpisRobotow::default();
        for line in linie {
            if line.is_empty() {
                if state == 1 {
                    entry = WpisRobotow::default();
                    state = 0;
                } else if state == 2 {
                    self.dodaj_entry(entry);
                    entry = WpisRobotow::default();
                    state = 0;
                }
            }
            let line = match line.find('#') {
                Some(i) => &line[..i],
                None => line,
            };
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            if let Some((klucz, wartosc)) = line.split_once(':') {
                let klucz = klucz.trim().to_lowercase();
                let wartosc = wartosc.trim();
                match klucz.as_str() {
                    "user-agent" => {
                        if state == 2 {
                            self.dodaj_entry(entry);
                            entry = WpisRobotow::default();
                        }
                        entry.useragents.push(wartosc.to_owned());
                        state = 1;
                    }
                    "disallow" => {
                        if state != 0 {
                            let mut allow = false;
                            let sciezka = if wartosc.is_empty() {
                                allow = true;
                                String::new()
                            } else {
                                normalize_path(wartosc)
                            };
                            entry.rules.push((sciezka, allow));
                            state = 2;
                        }
                    }
                    "allow" => {
                        if state != 0 {
                            entry.rules.push((normalize_path(wartosc), true));
                            state = 2;
                        }
                    }
                    "crawl-delay" => {
                        if state != 0 {
                            if !wartosc.is_empty()
                                && wartosc.chars().all(|c| c.is_ascii_digit())
                                && let Ok(delay) = wartosc.parse::<i64>()
                            {
                                entry.delay = Some(delay);
                            }
                            state = 2;
                        }
                    }
                    "request-rate" => {
                        if state != 0 {
                            let czesci: Vec<&str> = wartosc.split('/').collect();
                            if czesci.len() == 2 {
                                let a = czesci[0].trim();
                                let b = czesci[1].trim();
                                if !a.is_empty()
                                    && !b.is_empty()
                                    && a.chars().all(|c| c.is_ascii_digit())
                                    && b.chars().all(|c| c.is_ascii_digit())
                                    && let (Ok(requests), Ok(seconds)) = (a.parse::<i64>(), b.parse::<i64>())
                                {
                                    entry.req_rate = Some((requests, seconds));
                                }
                            }
                            state = 2;
                        }
                    }
                    "sitemap" => self.sitemaps.push(wartosc.to_owned()),
                    _ => {}
                }
            }
        }
        if state == 2 {
            self.dodaj_entry(entry);
        }
    }

    pub fn z_linii<'a>(linie: impl IntoIterator<Item = &'a str>) -> Self {
        let mut wynik = Robots::default();
        wynik.parsuj_linie(linie);
        wynik
    }

    fn dodaj_entry(&mut self, entry: WpisRobotow) {
        if entry.useragents.iter().any(|u| u == "*") {
            if self.default_entry.is_none() {
                self.default_entry = Some(entry);
            }
        } else {
            self.entries.push(entry);
        }
    }

    pub fn can_fetch(&self, useragent: &str, url: &str) -> bool {
        if self.disallow_all {
            return false;
        }
        if self.allow_all {
            return true;
        }
        if self.last_checked == 0.0 {
            return false;
        }
        let parsed = urlsplit(url);
        let adres = urlunsplit(
            None,
            None,
            &parsed.path,
            parsed.query.as_deref(),
            parsed.fragment.as_deref(),
        );
        let adres = normalize_path(&adres);
        let adres = if adres.is_empty() { "/".to_owned() } else { adres };
        for entry in &self.entries {
            if entry.applies_to(useragent) {
                return entry.allowance(&adres);
            }
        }
        if let Some(entry) = &self.default_entry {
            return entry.allowance(&adres);
        }
        true
    }

    pub fn crawl_delay(&self, useragent: &str) -> Option<i64> {
        if self.last_checked == 0.0 {
            return None;
        }
        for entry in &self.entries {
            if entry.applies_to(useragent) {
                return entry.delay;
            }
        }
        self.default_entry.as_ref().and_then(|entry| entry.delay)
    }

    pub fn request_rate(&self, useragent: &str) -> Option<(i64, i64)> {
        if self.last_checked == 0.0 {
            return None;
        }
        for entry in &self.entries {
            if entry.applies_to(useragent) {
                return entry.req_rate;
            }
        }
        self.default_entry.as_ref().and_then(|entry| entry.req_rate)
    }

    pub fn site_maps(&self) -> Option<&[String]> {
        if self.sitemaps.is_empty() {
            None
        } else {
            Some(&self.sitemaps)
        }
    }
}

impl std::fmt::Display for Robots {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let mut wpisy: Vec<String> = self.entries.iter().map(WpisRobotow::napis).collect();
        if let Some(entry) = &self.default_entry {
            wpisy.push(entry.napis());
        }
        f.write_str(&wpisy.join("\n\n"))
    }
}

// ------------------------------------------------------------------ funkcje strony

/// Fragment tekstu wokół `fraza` (jak `kontekst`).
pub fn kontekst(tekst: &str, fraza: &str, n: i64) -> String {
    let Some(bajt) = tekst.find(fraza) else {
        return String::new();
    };
    let i = tekst[..bajt].chars().count() as i64;
    let dlugosc = fraza.chars().count() as i64;
    let znaki: Vec<char> = tekst.chars().collect();
    let dl = znaki.len() as i64;
    let start = (i - n).max(0).min(dl);
    let koniec = (i + dlugosc + 25).max(0).min(dl);
    if start >= koniec {
        return String::new();
    }
    let wycinek: String = znaki[start as usize..koniec as usize].iter().collect();
    SPACJE.replace_all(&wycinek, " ").trim().to_owned()
}

/// Odcisk treści strony: bez liczb i spacji, SHA-256 (16 znaków hex).
pub fn odcisk(tekst: &str) -> String {
    let bez_spacji = SPACJE.replace_all(tekst, " ");
    let bez_cyfr = CYFRY.replace_all(&bez_spacji, "");
    let norm = bez_cyfr.trim().to_lowercase();
    skrot::sha256_hex(norm.as_bytes())[..16].to_owned()
}

/// Dane ukryte w HTML: lista (skąd, dane).
pub fn ladunki(surowy: &str) -> Vec<(String, Value)> {
    let mut out = Vec::new();
    let mut rsc = Vec::new();
    for m in SKRYPT.captures_iter(surowy) {
        let atr = &m[1];
        let tresc = m[2].trim();
        if tresc.contains("self.__next_f.push") {
            for s in RSC.captures_iter(tresc) {
                if let Ok(Value::String(wartosc)) = jarvo_fundament::json::loads(&s[1]) {
                    rsc.push(wartosc);
                }
            }
            continue;
        }
        let skad = if LDJSON.is_match(atr) {
            "json-ld"
        } else if NEXT_ID.is_match(atr) {
            "next-data"
        } else if NUXT_ID.is_match(atr) || NUXT_WIN.is_match(tresc) {
            "nuxt"
        } else {
            continue;
        };
        let tresc = CDATA.replace_all(tresc, "").trim().to_owned();
        match jarvo_fundament::json::loads(&tresc) {
            Ok(v) => out.push((skad.to_owned(), v)),
            Err(_) => out.push((skad.to_owned(), Value::String(html_unescape(&tresc)))),
        }
    }
    if !rsc.is_empty() {
        out.push(("rsc".to_owned(), Value::String(rsc.concat())));
    }
    out
}

/// Wynik zbierania ukrytych danych z jednego ładunku.
#[derive(Debug, Clone, Default)]
pub struct Ukryte {
    pub emaile: Vec<(String, String)>,
    pub telefony: Vec<String>,
    pub nip: Vec<String>,
    pub adres: Value,
    pub nazwa: Value,
    pub social: Vec<(String, String)>,
}

impl Ukryte {
    fn nowe() -> Self {
        Ukryte {
            adres: Value::Null,
            nazwa: Value::Null,
            ..Default::default()
        }
    }
}

struct Zbieracz<'a> {
    z: Ukryte,
    skad: &'a str,
    lowca: &'a dyn Lowca,
}

impl Zbieracz<'_> {
    fn emaile(&mut self, tekst: &str, ktx: &str) -> Result<(), BladStrony> {
        let tekst = tekst.replace("mailto:", " ");
        for e in self.lowca.emaile(&tekst)? {
            if !self.z.emaile.iter().any(|(x, _)| x == &e) {
                self.z.emaile.push((e, ktx.to_owned()));
            }
        }
        Ok(())
    }

    fn telefony(&mut self, tekst: &str) -> Result<(), BladStrony> {
        let nowe: Vec<String> = self
            .lowca
            .telefony(tekst)?
            .into_iter()
            .filter(|t| !self.z.telefony.contains(t))
            .collect();
        self.z.telefony.extend(nowe);
        Ok(())
    }

    fn nip(&mut self, tekst: &str) -> Result<(), BladStrony> {
        if let Some(n) = self.lowca.nip(tekst)?
            && !n.is_empty()
            && !self.z.nip.contains(&n)
        {
            self.z.nip.push(n);
        }
        Ok(())
    }

    fn social(&mut self, tekst: &str) -> Result<(), BladStrony> {
        for (nazwa, wz) in SOCIAL_RE.iter() {
            if self.z.social.iter().any(|(n, _)| n == nazwa) {
                continue;
            }
            if let Some(m) = wz.find(tekst) {
                let link = format!("https://{}", m.as_str().trim_end_matches(['/', '\\']));
                self.z.social.push(((*nazwa).to_owned(), link));
            }
        }
        Ok(())
    }

    fn pole(&mut self, klucz: &str, w: &str, rodzic: Option<&Value>) -> Result<(), BladStrony> {
        let k: String = klucz
            .to_lowercase()
            .chars()
            .filter(|c| !matches!(c, '-' | '_') && !c.is_whitespace())
            .collect();
        if w.contains('@') {
            let mut ktx = String::new();
            if let Some(Value::Object(m)) = rodzic {
                let mut czesci = Vec::new();
                for a in ["name", "jobTitle", "contactType"] {
                    if let Some(Value::String(s)) = m.get(a) {
                        czesci.push(s.as_str());
                    }
                }
                ktx = czesci.join(", ");
            }
            let ktx: String = ktx.chars().take(120).collect();
            self.emaile(w, &ktx)?;
        }
        let w_male = w.to_lowercase();
        if K_TEL.contains(&k.as_str()) || w_male.starts_with("tel:") {
            let tel = if w_male.starts_with("tel:") { &w[4..] } else { w };
            self.telefony(tel)?;
        }
        if K_NIP.contains(&k.as_str()) {
            self.nip(w)?;
        }
        if self.skad == "json-ld" && k == "address" && !prawdziwa(&self.z.adres) {
            self.z.adres = Value::String(w.trim().to_owned());
        }
        if w.chars().count() < 500 {
            self.social(w)?;
        }
        Ok(())
    }

    fn wezel(&mut self, x: &Value, klucz: &str, rodzic: Option<&Value>) -> Result<(), BladStrony> {
        match x {
            Value::Object(mapa) => {
                if self.skad == "json-ld" {
                    let typy: HashSet<String> = match mapa.get("@type") {
                        Some(Value::Array(a)) => {
                            a.iter().filter_map(|v| v.as_str().map(|s| s.to_lowercase())).collect()
                        }
                        Some(Value::String(s)) => std::iter::once(s.to_lowercase()).collect(),
                        _ => HashSet::new(),
                    };
                    if !prawdziwa(&self.z.adres)
                        && (mapa.get("streetAddress").is_some_and(prawdziwa)
                            || mapa.get("postalCode").is_some_and(prawdziwa))
                    {
                        let adres = adres_z_mapy(mapa);
                        self.z.adres = if adres.is_empty() {
                            Value::Null
                        } else {
                            Value::String(adres)
                        };
                    }
                    if !prawdziwa(&self.z.nazwa)
                        && !typy.is_empty()
                        && typy.iter().all(|t| {
                            !TYPY_NIE_FIRMA.contains(&t.as_str()) && t != "postaladdress" && t != "contactpoint"
                        })
                        && ["telephone", "email", "address", "taxID", "vatID", "legalName"]
                            .iter()
                            .any(|a| mapa.contains_key(*a))
                    {
                        self.z.nazwa = match mapa.get("legalName") {
                            Some(v) if prawdziwa(v) => v.clone(),
                            _ => mapa.get("name").cloned().unwrap_or(Value::Null),
                        };
                    }
                }
                for (k, v) in mapa {
                    self.wezel(v, k, Some(x))?;
                }
            }
            Value::Array(lista) => {
                for v in lista {
                    self.wezel(v, klucz, rodzic)?;
                }
            }
            Value::String(s) => self.pole(klucz, s, rodzic)?,
            Value::Number(n) if n.is_i64() || n.is_u64() => {
                let tekst = tekst_pythona(x);
                self.pole(klucz, &tekst, rodzic)?;
            }
            _ => {}
        }
        Ok(())
    }
}

fn adres_z_mapy(d: &Map<String, Value>) -> String {
    let mut czesci = Vec::new();
    for klucz in ["postalCode", "addressLocality"] {
        if let Some(Value::String(s)) = d.get(klucz) {
            czesci.push(s.as_str());
        }
    }
    let kod_miasto = czesci.join(" ").trim().to_owned();
    let mut wynik = Vec::new();
    if let Some(Value::String(s)) = d.get("streetAddress")
        && !s.trim().is_empty()
    {
        wynik.push(s.trim().to_owned());
    }
    if !kod_miasto.is_empty() {
        wynik.push(kod_miasto);
    }
    wynik.join(", ")
}

/// Z jednego ładunku: e-maile (z kontekstem węzła), telefony, NIP, adres i nazwa firmy (JSON-LD), profile social.
pub fn zbierz_ukryte(dane: &Value, skad: &str, lowca: &dyn Lowca) -> Result<Ukryte, BladStrony> {
    let mut zb = Zbieracz {
        z: Ukryte::nowe(),
        skad,
        lowca,
    };
    if let Value::String(tekst) = dane {
        zb.emaile(tekst, "")?;
        for m in K_TEKST.captures_iter(tekst) {
            let klucz = m[1].to_lowercase();
            if matches!(klucz.as_str(), "nip" | "taxid" | "vatid") {
                zb.nip(&m[2])?;
            } else {
                zb.telefony(&m[2])?;
            }
        }
        for m in TEL_UKRYTY.captures_iter(tekst) {
            zb.telefony(&m[1])?;
        }
        zb.social(tekst)?;
        return Ok(zb.z);
    }
    if skad == "nuxt"
        && let Value::Array(lista) = dane
    {
        for d in lista {
            if let Value::Object(mapa) = d {
                for (k, i) in mapa {
                    let indeks = match i {
                        Value::Number(n) if n.is_i64() || n.is_u64() => n.as_u64(),
                        _ => None,
                    };
                    let Some(indeks) = indeks else { continue };
                    let Some(wartosc) = lista.get(indeks as usize) else {
                        continue;
                    };
                    let tekst = match wartosc {
                        Value::String(s) => s.clone(),
                        Value::Number(n) if n.is_i64() || n.is_u64() => tekst_pythona(wartosc),
                        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
                        _ => continue,
                    };
                    zb.pole(k, &tekst, Some(d))?;
                }
            }
        }
    }
    zb.wezel(dane, "", None)?;
    Ok(zb.z)
}

fn lista_wyniku<'a>(wynik: &'a mut Map<String, Value>, klucz: &str) -> Result<&'a mut Vec<Value>, BladStrony> {
    match wynik.get_mut(klucz) {
        Some(Value::Array(a)) => Ok(a),
        Some(v) => Err(BladStrony::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'append'", fundament::json::typ_pythona(v)),
        ))),
        None => Err(BladStrony::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned()))),
    }
}

fn slownik_wyniku<'a>(
    wynik: &'a mut Map<String, Value>,
    klucz: &str,
) -> Result<&'a mut Map<String, Value>, BladStrony> {
    match wynik.get_mut(klucz) {
        Some(Value::Object(m)) => Ok(m),
        Some(v) => Err(BladStrony::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "'{}' object does not support item assignment",
                fundament::json::typ_pythona(v)
            ),
        ))),
        None => Err(BladStrony::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned()))),
    }
}

/// Dopisuje do wyniku strony to, czego nie było w widocznym tekście; `ukryte` mówi, co który ładunek zawierał.
pub fn dolacz_ukryte(
    wynik: &mut Map<String, Value>,
    z: &Ukryte,
    skad: &str,
    url: &str,
    lowca: &dyn Lowca,
) -> Result<(), BladStrony> {
    let mut pola: Vec<&'static str> = Vec::new();
    let mut nowe = 0i64;
    for (e, ktx) in &z.emaile {
        pola.push("e-mail");
        let istnieje = wynik
            .get("emaile")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|x| x.get("email").and_then(Value::as_str) == Some(e)));
        if !istnieje {
            let rodzaj = lowca.typ_emaila(e)?;
            let mut wpis = Map::new();
            wpis.insert("email".to_owned(), Value::String(e.clone()));
            wpis.insert("rodzaj".to_owned(), Value::String(rodzaj));
            wpis.insert("zrodlo".to_owned(), Value::String(url.to_owned()));
            wpis.insert("kontekst".to_owned(), Value::String(ktx.clone()));
            wpis.insert("skad".to_owned(), Value::String(skad.to_owned()));
            lista_wyniku(wynik, "emaile")?.push(Value::Object(wpis));
            nowe += 1;
        }
    }
    for t in &z.telefony {
        pola.push("telefon");
        let istnieje = wynik
            .get("telefony")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|x| x.get("numer").and_then(Value::as_str) == Some(t)));
        if !istnieje {
            let mut wpis = Map::new();
            wpis.insert("numer".to_owned(), Value::String(t.clone()));
            wpis.insert("zrodlo".to_owned(), Value::String(url.to_owned()));
            wpis.insert("skad".to_owned(), Value::String(skad.to_owned()));
            lista_wyniku(wynik, "telefony")?.push(Value::Object(wpis));
            nowe += 1;
        }
    }
    for n in &z.nip {
        pola.push("NIP");
        let istnieje = wynik
            .get("nip")
            .and_then(Value::as_array)
            .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(n)));
        if !istnieje {
            lista_wyniku(wynik, "nip")?.push(Value::String(n.clone()));
            nowe += 1;
        }
    }
    for (nazwa, link) in &z.social {
        pola.push("social");
        let istnieje = wynik
            .get("social")
            .and_then(Value::as_object)
            .is_some_and(|m| m.contains_key(nazwa));
        if !istnieje {
            slownik_wyniku(wynik, "social")?.insert(nazwa.clone(), Value::String(link.clone()));
            nowe += 1;
        }
    }
    for klucz in ["adres", "nazwa"] {
        let wartosc = if klucz == "adres" { &z.adres } else { &z.nazwa };
        if prawdziwa(wartosc) {
            pola.push(klucz);
            let puste = match wynik.get(klucz) {
                Some(v) => !prawdziwa(v),
                None => {
                    return Err(BladStrony::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned())));
                }
            };
            if puste {
                let mut wpis = Map::new();
                wpis.insert("tekst".to_owned(), wartosc.clone());
                wpis.insert("zrodlo".to_owned(), Value::String(url.to_owned()));
                wpis.insert("skad".to_owned(), Value::String(skad.to_owned()));
                wynik.insert(klucz.to_owned(), Value::Object(wpis));
                nowe += 1;
            }
        }
    }
    if !pola.is_empty() {
        pola.sort_unstable();
        pola.dedup();
        let mut wpis = Map::new();
        wpis.insert("skad".to_owned(), Value::String(skad.to_owned()));
        wpis.insert("zrodlo".to_owned(), Value::String(url.to_owned()));
        wpis.insert(
            "pola".to_owned(),
            Value::Array(pola.into_iter().map(|p| Value::String(p.to_owned())).collect()),
        );
        wpis.insert("nowe".to_owned(), Value::Number(nowe.into()));
        lista_wyniku(wynik, "ukryte")?.push(Value::Object(wpis));
    }
    Ok(())
}

/// `czytaj(url)`: pobiera stronę i parsuje ją czytnikiem.
pub fn czytaj(
    url: &str,
    lowca: &dyn Lowca,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(String, Czytnik), BladStrony> {
    sprawdz_przerwanie(przerwanie)?;
    let (kod, tresc) = lowca.http(url, 24, Some(&[("Accept", "text/html,application/xhtml+xml")]))?;
    if kod != 200 {
        return Err(BladStrony::Polaczenie(format!("{url}: HTTP {kod}")));
    }
    let mut c = Czytnik::nowy();
    c.feed(&tresc);
    Ok((tresc, c))
}

/// Linie `robots.txt` dla `start` (pusta lista przy braku odpowiedzi, błędzie transportu albo blokadzie).
pub fn robots_linie(
    start: &str,
    lowca: &dyn Lowca,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<String>, BladStrony> {
    let u = urlsplit(start);
    let url = format!("{}://{}/robots.txt", u.scheme, u.netloc);
    sprawdz_przerwanie(przerwanie)?;
    match lowca.http(&url, 24, None) {
        Ok((200, tresc)) => Ok(fundament::tekst::linie(&tresc).into_iter().map(str::to_owned).collect()),
        Ok(_) => Ok(Vec::new()),
        Err(BladLowcy::Polaczenie(_) | BladLowcy::Blokada(_)) => Ok(Vec::new()),
        Err(e) => Err(e.into()),
    }
}

/// Reguły `robots.txt` dla `start` jako obiekt `Robots`.
pub fn robots(
    start: &str,
    lowca: &dyn Lowca,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Robots, BladStrony> {
    let linie = robots_linie(start, lowca, przerwanie)?;
    Ok(Robots::z_linii(linie.iter().map(String::as_str)))
}

fn formularz_w_htm(surowy: &str) -> bool {
    for otw in FORM_OTW.find_iter(surowy) {
        let ogon = &surowy[otw.end()..];
        let zamkniecie = FORM_ZAMKNIECIE.find(ogon).map_or(ogon.len(), |m| m.start());
        for m in FORM_SLOWO.find_iter(ogon) {
            if m.start() >= zamkniecie {
                break;
            }
            if ogon[..m.start()].chars().count() <= 4000 {
                return true;
            }
        }
    }
    false
}

fn przytnij(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn wstaw_wartosc(mapa: &mut Map<String, Value>, klucz: &str, wartosc: Value) {
    mapa.insert(klucz.to_owned(), wartosc);
}

/// Kontakt ze strony `start` (jak `kontakt`).
pub fn kontakt(
    start: &str,
    max_stron: i64,
    z_html: Option<&str>,
    lowca: &dyn Lowca,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladStrony> {
    let mut start = start.to_owned();
    if !start.contains("://") {
        start = format!("https://{start}");
    }
    let dom = lowca.domena(&start)?;
    let rp = if z_html.is_none() {
        Some(robots(&start, lowca, przerwanie)?)
    } else {
        None
    };
    let mut wynik = Map::new();
    wstaw_wartosc(&mut wynik, "domena", Value::String(dom.clone()));
    wstaw_wartosc(&mut wynik, "url", Value::String(start.clone()));
    wstaw_wartosc(&mut wynik, "tytul", Value::String(String::new()));
    wstaw_wartosc(&mut wynik, "opis", Value::String(String::new()));
    wstaw_wartosc(&mut wynik, "strony", Value::Array(Vec::new()));
    wstaw_wartosc(&mut wynik, "emaile", Value::Array(Vec::new()));
    wstaw_wartosc(&mut wynik, "telefony", Value::Array(Vec::new()));
    wstaw_wartosc(&mut wynik, "formularz", Value::Null);
    wstaw_wartosc(&mut wynik, "kariera", Value::Null);
    wstaw_wartosc(&mut wynik, "technologie", Value::Array(Vec::new()));
    wstaw_wartosc(&mut wynik, "nip", Value::Array(Vec::new()));
    wstaw_wartosc(&mut wynik, "social", Value::Object(Map::new()));
    wstaw_wartosc(&mut wynik, "odcisk", Value::Null);
    wstaw_wartosc(&mut wynik, "nazwa", Value::Null);
    wstaw_wartosc(&mut wynik, "adres", Value::Null);
    wstaw_wartosc(&mut wynik, "ukryte", Value::Array(Vec::new()));
    wstaw_wartosc(&mut wynik, "pominiete_robots", Value::Array(Vec::new()));
    wstaw_wartosc(&mut wynik, "bledy", Value::Array(Vec::new()));
    let mut max_stron = max_stron;
    if z_html.is_some() {
        wstaw_wartosc(&mut wynik, "odczyt", Value::String("camoufox".to_owned()));
        max_stron = 1;
    }
    let pierwszy = start.split('#').next().unwrap_or("").to_owned();
    let mut kolejka: VecDeque<String> = VecDeque::from([pierwszy]);
    let mut widziane: HashSet<String> = HashSet::new();
    while !kolejka.is_empty()
        && (wynik.get("strony").and_then(Value::as_array).map_or(0, |a| a.len()) as i64) < max_stron
    {
        sprawdz_przerwanie(przerwanie)?;
        let url = kolejka
            .pop_front()
            .unwrap_or_default()
            .split('#')
            .next()
            .unwrap_or("")
            .to_owned();
        if !widziane.insert(url.clone()) {
            continue;
        }
        if let Some(rp) = &rp {
            let ua = lowca.ua()?;
            if !rp.can_fetch(&ua, &url) {
                wynik
                    .get_mut("pominiete_robots")
                    .and_then(Value::as_array_mut)
                    .expect("lista pominiętych")
                    .push(Value::String(url));
                continue;
            }
        }
        let (surowy, c) = match z_html {
            Some(html) => {
                let mut c = Czytnik::nowy();
                c.feed(html);
                (html.to_owned(), c)
            }
            None => match czytaj(&url, lowca, przerwanie) {
                Ok(w) => w,
                Err(BladStrony::Polaczenie(e)) => {
                    wynik
                        .get_mut("bledy")
                        .and_then(Value::as_array_mut)
                        .expect("lista błędów")
                        .push(Value::String(e));
                    continue;
                }
                Err(e) => return Err(e),
            },
        };
        wynik
            .get_mut("strony")
            .and_then(Value::as_array_mut)
            .expect("lista stron")
            .push(Value::String(url.clone()));
        let caly = html_unescape(&c.tekst.concat());
        let tekst = caly.replace(ODSTEP, " ");
        let odcisk_pusty = wynik.get("odcisk").is_none_or(|v| !prawdziwa(v));
        if url == start || odcisk_pusty {
            wstaw_wartosc(&mut wynik, "tytul", Value::String(c.tytul.trim().to_owned()));
            wstaw_wartosc(&mut wynik, "opis", Value::String(c.opis.trim().to_owned()));
            let bez_odstepu = caly.replace(ODSTEP, "");
            wstaw_wartosc(&mut wynik, "odcisk", Value::String(odcisk(&bez_odstepu)));
        }
        let mailto: Vec<String> = c
            .linki
            .iter()
            .filter(|(h, _)| h.to_lowercase().starts_with("mailto:"))
            .map(|(h, _)| {
                let bez = &h[7..];
                let przed = bez.split('?').next().unwrap_or("");
                unquote(przed)
            })
            .collect();
        let tekst_do_maili = format!("{} {}", mailto.join(" "), tekst);
        let mut odslon_lower: Option<String> = None;
        for e in lowca.emaile(&tekst_do_maili)? {
            let istnieje = wynik
                .get("emaile")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|x| x.get("email").and_then(Value::as_str) == Some(&e)));
            if !istnieje {
                let rodzaj = lowca.typ_emaila(&e)?;
                if odslon_lower.is_none() {
                    odslon_lower = Some(lowca.odslon(&tekst)?.to_lowercase());
                }
                let ktx = kontekst(odslon_lower.as_deref().unwrap_or(""), &e, 70);
                let mut wpis = Map::new();
                wpis.insert("email".to_owned(), Value::String(e));
                wpis.insert("rodzaj".to_owned(), Value::String(rodzaj));
                wpis.insert("zrodlo".to_owned(), Value::String(url.clone()));
                wpis.insert("kontekst".to_owned(), Value::String(ktx));
                wynik
                    .get_mut("emaile")
                    .and_then(Value::as_array_mut)
                    .expect("lista e-maili")
                    .push(Value::Object(wpis));
            }
        }
        let tel: Vec<String> = c
            .linki
            .iter()
            .filter(|(h, _)| h.to_lowercase().starts_with("tel:"))
            .map(|(h, _)| h[4..].to_owned())
            .collect();
        let bez_id = IDENTYFIKATORY.replace_all(&tekst, " ");
        let tekst_do_tel = format!("{} {}", tel.join(" "), bez_id);
        for t in lowca.telefony(&tekst_do_tel)? {
            let istnieje = wynik
                .get("telefony")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|x| x.get("numer").and_then(Value::as_str) == Some(&t)));
            if !istnieje {
                let mut wpis = Map::new();
                wpis.insert("numer".to_owned(), Value::String(t));
                wpis.insert("zrodlo".to_owned(), Value::String(url.clone()));
                wynik
                    .get_mut("telefony")
                    .and_then(Value::as_array_mut)
                    .expect("lista telefonów")
                    .push(Value::Object(wpis));
            }
        }
        let formularz_pusty = wynik.get("formularz").is_none_or(|v| !prawdziwa(v));
        if formularz_pusty && formularz_w_htm(&surowy) {
            wstaw_wartosc(&mut wynik, "formularz", Value::String(url.clone()));
        }
        for (nazwa, wz) in TECH_RE.iter() {
            let istnieje = wynik
                .get("technologie")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(*nazwa)));
            if !istnieje && wz.is_match(&surowy) {
                wynik
                    .get_mut("technologie")
                    .and_then(Value::as_array_mut)
                    .expect("lista technologii")
                    .push(Value::String((*nazwa).to_owned()));
            }
        }
        for m in NIP_RE.captures_iter(&tekst) {
            if let Some(n) = lowca.nip(&m[1])?
                && !n.is_empty()
            {
                let istnieje = wynik
                    .get("nip")
                    .and_then(Value::as_array)
                    .is_some_and(|a| a.iter().any(|x| x.as_str() == Some(&n)));
                if !istnieje {
                    wynik
                        .get_mut("nip")
                        .and_then(Value::as_array_mut)
                        .expect("lista NIP")
                        .push(Value::String(n));
                }
            }
        }
        for (nazwa, wz) in SOCIAL_RE.iter() {
            let istnieje = wynik
                .get("social")
                .and_then(Value::as_object)
                .is_some_and(|m| m.contains_key(*nazwa));
            if !istnieje && let Some(m) = wz.find(&surowy) {
                let link = format!("https://{}", m.as_str().trim_end_matches(['/', '\\']));
                wynik
                    .get_mut("social")
                    .and_then(Value::as_object_mut)
                    .expect("słownik social")
                    .insert((*nazwa).to_owned(), Value::String(link));
            }
        }
        for (skad, dane) in ladunki(&surowy) {
            let z = zbierz_ukryte(&dane, &skad, lowca)?;
            dolacz_ukryte(&mut wynik, &z, &skad, &url, lowca)?;
        }
        for (href, atekst) in &c.linki {
            let cel = urljoin(&url, href);
            let cel = cel.split('#').next().unwrap_or("").to_owned();
            if lowca.domena(&cel)? != dom || !cel.starts_with("http") || EXT_RE.is_match(&cel) {
                continue;
            }
            let czesci = urlsplit(&cel);
            let znacznik = format!("{} {}", czesci.path, atekst);
            let kariera_pusta = wynik.get("kariera").is_none_or(|v| !prawdziwa(v));
            if KARIERA.is_match(&znacznik) && kariera_pusta {
                wstaw_wartosc(&mut wynik, "kariera", Value::String(cel.clone()));
            }
            if url == start && PODSTRONY.is_match(&znacznik) && !widziane.contains(&cel) && !kolejka.contains(&cel) {
                kolejka.push_back(cel);
            }
        }
    }
    Ok(Value::Object(wynik))
}

// ------------------------------------------------------------------ CLI

enum Polecenie {
    Kontakt {
        url: String,
        max_stron: i64,
        json: bool,
        z_html: Option<String>,
    },
    Zmiana {
        url: String,
        baza: String,
    },
}

fn liczba_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    let mut czesci = reszta.splitn(2, '.');
    let calosc = czesci.next().unwrap_or("");
    match czesci.next() {
        None => !calosc.is_empty() && calosc.chars().all(|c| c.is_ascii_digit()),
        Some(ulamek) => {
            calosc.chars().all(|c| c.is_ascii_digit())
                && !ulamek.is_empty()
                && ulamek.chars().all(|c| c.is_ascii_digit())
        }
    }
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.starts_with('-') && s != "-" && !liczba_ujemna(s)
}

fn wez_wartosc(
    iterator: &mut std::iter::Peekable<std::slice::Iter<'_, String>>,
    wbudowana: Option<String>,
    blad: impl FnOnce() -> String,
) -> Result<String, String> {
    if let Some(w) = wbudowana {
        return Ok(w);
    }
    match iterator.peek() {
        Some(n) if !wyglada_na_opcje(n) => Ok(iterator.next().cloned().unwrap_or_default()),
        _ => Err(blad()),
    }
}

fn parsuj_kontakt(prog: &str, reszta: &[String]) -> Result<Result<Polecenie, String>, String> {
    let szablon = POMOC_KONTAKT;
    let mut url: Option<String> = None;
    let mut extra: Vec<String> = Vec::new();
    let mut max_stron: i64 = 8;
    let mut json = false;
    let mut z_html: Option<String> = None;
    let mut iterator = reszta.iter().peekable();
    while let Some(arg) = iterator.next() {
        if arg == "-h" || arg == "--help" {
            return Ok(Err(podstaw_prog(szablon, prog)));
        }
        let (nazwa, wbudowana) = match arg.split_once('=') {
            Some((n, w)) => (n, Some(w.to_owned())),
            None => (arg.as_str(), None),
        };
        match nazwa {
            "--json" => {
                if let Some(w) = wbudowana {
                    return Err(blad_argumentu(
                        szablon,
                        prog,
                        Some("kontakt"),
                        &format!(
                            "argument --json: ignored explicit argument {}",
                            jarvo_fundament::system::repr_napisu(&w)
                        ),
                    ));
                }
                json = true;
            }
            "--max-stron" => {
                let w = wez_wartosc(&mut iterator, wbudowana, || {
                    brak_wartosci(prog, szablon, "kontakt", "--max-stron")
                })?;
                max_stron = fundament::json::parsuj::<i64>(&w).ok_or_else(|| {
                    blad_argumentu(
                        szablon,
                        prog,
                        Some("kontakt"),
                        &format!(
                            "argument --max-stron: invalid int value: {}",
                            jarvo_fundament::system::repr_napisu(&w)
                        ),
                    )
                })?;
            }
            "--z-html" => {
                z_html = Some(wez_wartosc(&mut iterator, wbudowana, || {
                    brak_wartosci(prog, szablon, "kontakt", "--z-html")
                })?);
            }
            _ if arg.starts_with('-') && arg != "-" => {
                let reszta: Vec<String> = std::iter::once(arg.clone()).chain(iterator.cloned()).collect();
                return Err(blad_argumentu(
                    POMOC_TOP,
                    prog,
                    None,
                    &format!("unrecognized arguments: {}", reszta.join(" ")),
                ));
            }
            _ => {
                if url.is_none() {
                    url = Some(arg.clone());
                } else {
                    extra.push(arg.clone());
                }
            }
        }
    }
    if url.is_none() {
        return Err(blad_argumentu(
            szablon,
            prog,
            Some("kontakt"),
            "the following arguments are required: url",
        ));
    }
    if !extra.is_empty() {
        return Err(blad_argumentu(
            POMOC_TOP,
            prog,
            None,
            &format!("unrecognized arguments: {}", extra.join(" ")),
        ));
    }
    Ok(Ok(Polecenie::Kontakt {
        url: url.unwrap_or_default(),
        max_stron,
        json,
        z_html,
    }))
}

fn parsuj_zmiana(prog: &str, reszta: &[String]) -> Result<Result<Polecenie, String>, String> {
    let szablon = POMOC_ZMIANA;
    let mut url: Option<String> = None;
    let mut baza: Option<String> = None;
    let mut extra: Vec<String> = Vec::new();
    let mut iterator = reszta.iter().peekable();
    while let Some(arg) = iterator.next() {
        if arg == "-h" || arg == "--help" {
            return Ok(Err(podstaw_prog(szablon, prog)));
        }
        let (nazwa, wbudowana) = match arg.split_once('=') {
            Some((n, w)) => (n, Some(w.to_owned())),
            None => (arg.as_str(), None),
        };
        match nazwa {
            "--baza" => {
                baza = Some(wez_wartosc(&mut iterator, wbudowana, || {
                    brak_wartosci(prog, szablon, "zmiana", "--baza")
                })?);
            }
            _ if arg.starts_with('-') && arg != "-" => {
                let reszta: Vec<String> = std::iter::once(arg.clone()).chain(iterator.cloned()).collect();
                return Err(blad_argumentu(
                    POMOC_TOP,
                    prog,
                    None,
                    &format!("unrecognized arguments: {}", reszta.join(" ")),
                ));
            }
            _ => {
                if url.is_none() {
                    url = Some(arg.clone());
                } else {
                    extra.push(arg.clone());
                }
            }
        }
    }
    let mut brak = Vec::new();
    if url.is_none() {
        brak.push("url");
    }
    if baza.is_none() {
        brak.push("--baza");
    }
    if !brak.is_empty() {
        return Err(blad_argumentu(
            szablon,
            prog,
            Some("zmiana"),
            &format!("the following arguments are required: {}", brak.join(", ")),
        ));
    }
    if !extra.is_empty() {
        return Err(blad_argumentu(
            POMOC_TOP,
            prog,
            None,
            &format!("unrecognized arguments: {}", extra.join(" ")),
        ));
    }
    Ok(Ok(Polecenie::Zmiana {
        url: url.unwrap_or_default(),
        baza: baza.unwrap_or_default(),
    }))
}

fn parsuj_argv(argv: &[String], prog: &str) -> Result<Result<Polecenie, String>, String> {
    let Some(pierwszy) = argv.first() else {
        return Err(blad_argumentu(
            POMOC_TOP,
            prog,
            None,
            "the following arguments are required: cmd",
        ));
    };
    if pierwszy == "-h" || pierwszy == "--help" {
        return Ok(Err(podstaw_prog(POMOC_TOP, prog)));
    }
    let reszta = &argv[1..];
    match pierwszy.as_str() {
        "kontakt" => parsuj_kontakt(prog, reszta),
        "zmiana" => parsuj_zmiana(prog, reszta),
        _ => {
            if pierwszy.starts_with('-') {
                return Err(blad_argumentu(
                    POMOC_TOP,
                    prog,
                    None,
                    "the following arguments are required: cmd",
                ));
            }
            Err(blad_argumentu(
                POMOC_TOP,
                prog,
                None,
                &format!(
                    "argument cmd: invalid choice: {} (choose from kontakt, zmiana)",
                    jarvo_fundament::system::repr_napisu(pierwszy)
                ),
            ))
        }
    }
}

fn pozycja_bledu(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let poczatek_wiersza: usize = tekst
        .split_inclusive('\n')
        .take(wiersz.saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        .min(tekst.len());
    let mut bajt = (poczatek_wiersza + kolumna.saturating_sub(1)).min(tekst.len());
    while !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    tekst[..bajt].chars().count()
}

fn wczytaj_json_plik(p: &Path) -> Result<Value, Blad> {
    let tekst = przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10)?;
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst,
            pozycja: 0,
        });
    }
    jarvo_fundament::json::loads(&tekst).map_err(|e| {
        let pelny = e.to_string();
        let komunikat = pelny
            .strip_suffix(&format!(" at line {} column {}", e.line(), e.column()))
            .unwrap_or(&pelny);
        Blad::Json {
            komunikat: komunikat.to_owned(),
            pozycja: pozycja_bledu(&tekst, e.line(), e.column()),
            dokument: tekst.clone(),
        }
    })
}

fn czytaj_plik_replace(p: &Path) -> Result<String, Blad> {
    let dane = fs::read(p).map_err(|e| Blad::systemu(e, p))?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

fn zapisz_tekst_python(p: &Path, tekst: &str) -> Result<(), Blad> {
    let tekst = if cfg!(windows) {
        tekst.replace('\n', "\r\n")
    } else {
        tekst.to_owned()
    };
    fs::write(p, tekst.as_bytes()).map_err(|e| Blad::systemu(e, p))
}

fn pominiete_lub_bledy(wynik: &Value) -> Vec<String> {
    let lista = |klucz: &str| -> Vec<String> {
        wynik
            .get(klucz)
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
            .unwrap_or_default()
    };
    let bledy = lista("bledy");
    if !bledy.is_empty() {
        bledy
    } else {
        lista("pominiete_robots")
    }
}

/// Polecenie CLI: parser, komenda i kody wyjścia jak w Pythonie.
pub fn main_cli(
    argv: &[String],
    prog: &str,
    lowca: &dyn Lowca,
    wyjscie: &dyn Wyjscie,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, BladStrony> {
    let polecenie = match parsuj_argv(argv, prog) {
        Ok(Ok(p)) => p,
        Ok(Err(tekst)) => return Ok(WynikMain::Pomoc(tekst)),
        Err(tekst) => return Ok(WynikMain::BladArgumentow(tekst)),
    };
    let (url_arg, max_stron, json, z_html_sciezka, baza) = match polecenie {
        Polecenie::Kontakt {
            url,
            max_stron,
            json,
            z_html,
        } => (url, max_stron, json, z_html, None),
        Polecenie::Zmiana { url, baza } => (url, 1, false, None, Some(baza)),
    };
    let mut z_html = None;
    if let Some(sciezka) = z_html_sciezka
        && !sciezka.is_empty()
    {
        z_html = Some(czytaj_plik_replace(Path::new(&sciezka))?);
    }
    let w = match kontakt(&url_arg, max_stron, z_html.as_deref(), lowca, przerwanie) {
        Ok(w) => w,
        Err(BladStrony::Blokada(e)) => {
            wyjscie.linia(true, &format!("✗ blokada: {e}"))?;
            return Ok(WynikMain::Kod(3));
        }
        Err(e) => return Err(e),
    };
    let strony_len = w.get("strony").and_then(Value::as_array).map_or(0, |a| a.len());
    if strony_len == 0 {
        let lista = pominiete_lub_bledy(&w);
        let opis = if lista.is_empty() {
            "brak".to_owned()
        } else {
            lista.join("; ")
        };
        wyjscie.linia(true, &format!("✗ {url_arg}: nie udało się pobrać strony ({opis})"))?;
        return Ok(WynikMain::Kod(1));
    }
    if let Some(baza_sciezka) = baza {
        let baza = PathBuf::from(baza_sciezka);
        let stare = if baza.is_file() {
            wczytaj_json_plik(&baza)?
        } else {
            Value::Object(Map::new())
        };
        let domena = w.get("domena").and_then(Value::as_str).unwrap_or("").to_owned();
        let odcisk_val = w.get("odcisk").cloned().unwrap_or(Value::Null);
        let mut mapa = match stare {
            Value::Object(m) => m,
            inne => {
                return Err(BladStrony::Rdzen(Blad::komunikat(
                    Rodzaj::BrakAtrybutu,
                    format!(
                        "'{}' object has no attribute 'get'",
                        fundament::json::typ_pythona(&inne)
                    ),
                )));
            }
        };
        let poprzedni = mapa.get(&domena).cloned();
        mapa.insert(domena.clone(), odcisk_val.clone());
        let rodzic = rodzic_pathlib(&baza);
        fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
        let tekst = dumps(&Value::Object(mapa), false, false, Some(1));
        zapisz_tekst_python(&baza, &tekst)?;
        let stan = match &poprzedni {
            None | Some(Value::Null) => "pierwszy odczyt (baza)",
            Some(v) if v == &odcisk_val => "bez zmian",
            Some(_) => "ZMIANA",
        };
        let mut out = Map::new();
        out.insert("domena".to_owned(), Value::String(domena));
        out.insert("stan".to_owned(), Value::String(stan.to_owned()));
        out.insert("odcisk".to_owned(), odcisk_val);
        out.insert("poprzedni".to_owned(), poprzedni.unwrap_or(Value::Null));
        wyjscie.linia(false, &dumps(&Value::Object(out), false, false, None))?;
        return Ok(WynikMain::Kod(0));
    }
    if json {
        wyjscie.linia(false, &dumps(&w, false, false, Some(1)))?;
        return Ok(WynikMain::Kod(0));
    }
    let domena = w.get("domena").and_then(Value::as_str).unwrap_or("");
    let tytul = w.get("tytul").and_then(Value::as_str).unwrap_or("");
    wyjscie.linia(false, &format!("{domena} · {}", przytnij(tytul, 80)))?;
    let technologie = w
        .get("technologie")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", "))
        .unwrap_or_default();
    let nip = w
        .get("nip")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", "))
        .unwrap_or_default();
    wyjscie.linia(
        false,
        &format!(
            "  strony: {}, technologie: {}, NIP: {}",
            strony_len,
            if technologie.is_empty() {
                "–"
            } else {
                technologie.as_str()
            },
            if nip.is_empty() { "–" } else { nip.as_str() }
        ),
    )?;
    if let Some(emaile) = w.get("emaile").and_then(Value::as_array) {
        for e in emaile {
            let email = e.get("email").and_then(Value::as_str).unwrap_or("");
            let rodzaj = e.get("rodzaj").and_then(Value::as_str).unwrap_or("");
            let zrodlo = e.get("zrodlo").and_then(Value::as_str).unwrap_or("");
            let kontekst = e.get("kontekst").and_then(Value::as_str).unwrap_or("");
            wyjscie.linia(
                false,
                &format!("  e-mail {email} ({rodzaj}) · {zrodlo} · „{}”", przytnij(kontekst, 90)),
            )?;
        }
    }
    if let Some(telefony) = w.get("telefony").and_then(Value::as_array) {
        for t in telefony.iter().take(5) {
            let numer = t.get("numer").and_then(Value::as_str).unwrap_or("");
            let zrodlo = t.get("zrodlo").and_then(Value::as_str).unwrap_or("");
            wyjscie.linia(false, &format!("  tel. {numer} · {zrodlo}"))?;
        }
    }
    let puste_na_kreske = |v: Option<&Value>| -> String {
        match v.and_then(Value::as_str) {
            Some(s) if !s.is_empty() => s.to_owned(),
            _ => "–".to_owned(),
        }
    };
    let social = w
        .get("social")
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect::<Vec<_>>().join(", "))
        .unwrap_or_default();
    wyjscie.linia(
        false,
        &format!(
            "  formularz: {} · kariera: {} · social: {}",
            puste_na_kreske(w.get("formularz")),
            puste_na_kreske(w.get("kariera")),
            if social.is_empty() { "–" } else { social.as_str() }
        ),
    )?;
    if let Some(adres) = w.get("adres")
        && prawdziwa(adres)
    {
        let tekst = adres.get("tekst").and_then(Value::as_str).unwrap_or("");
        let skad = adres.get("skad").and_then(Value::as_str).unwrap_or("");
        let zrodlo = adres.get("zrodlo").and_then(Value::as_str).unwrap_or("");
        wyjscie.linia(false, &format!("  adres: {tekst} · {skad} · {zrodlo}"))?;
    }
    if let Some(ukryte) = w.get("ukryte").and_then(Value::as_array) {
        for u in ukryte {
            let skad = u.get("skad").and_then(Value::as_str).unwrap_or("");
            let zrodlo = u.get("zrodlo").and_then(Value::as_str).unwrap_or("");
            let pola = u
                .get("pola")
                .and_then(Value::as_array)
                .map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", "))
                .unwrap_or_default();
            let nowe = u.get("nowe").and_then(Value::as_i64).unwrap_or(0);
            wyjscie.linia(
                false,
                &format!("  dane ukryte ({skad}) · {zrodlo}: {pola}; nowe wartości: {nowe}"),
            )?;
        }
    }
    let pominiete = w
        .get("pominiete_robots")
        .and_then(Value::as_array)
        .map_or(0, |a| a.len());
    if pominiete > 0 {
        wyjscie.linia(false, &format!("  pominięte (robots.txt): {pominiete}"))?;
    }
    Ok(WynikMain::Kod(0))
}

#[cfg(test)]
mod testy {
    use std::cell::RefCell;
    use std::collections::HashMap;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    struct FakeLowca {
        odpowiedzi: HashMap<String, Result<(i64, String), BladLowcy>>,
        ua: String,
    }

    impl FakeLowca {
        fn nowy() -> Self {
            FakeLowca {
                odpowiedzi: HashMap::new(),
                ua: "Mozilla/5.0 (compatible; jarvo-lowca/1.0; +https://jarvo.pl)".to_owned(),
            }
        }
    }

    impl Lowca for FakeLowca {
        fn http(
            &self,
            url: &str,
            _pamiec_h: i64,
            _naglowki: Option<&[(&str, &str)]>,
        ) -> Result<(i64, String), BladLowcy> {
            match self.odpowiedzi.get(url) {
                Some(Ok((kod, tresc))) => Ok((*kod, tresc.clone())),
                Some(Err(BladLowcy::Polaczenie(t))) => Err(BladLowcy::Polaczenie(t.clone())),
                Some(Err(BladLowcy::Blokada(t))) => Err(BladLowcy::Blokada(t.clone())),
                Some(Err(BladLowcy::Python)) => Err(BladLowcy::Python),
                None => Ok((404, String::new())),
            }
        }

        fn domena(&self, url: &str) -> Result<String, BladLowcy> {
            let czesci = urlsplit(url);
            let host = czesci
                .netloc
                .rsplit('@')
                .next()
                .unwrap_or("")
                .split(':')
                .next()
                .unwrap_or("")
                .to_lowercase();
            Ok(host.strip_prefix("www.").unwrap_or(&host).to_owned())
        }

        fn ua(&self) -> Result<String, BladLowcy> {
            Ok(self.ua.clone())
        }

        fn emaile(&self, tekst: &str) -> Result<Vec<String>, BladLowcy> {
            let mut wynik = Vec::new();
            for slowo in tekst
                .split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '.' | '@' | '_' | '-') || !c.is_ascii()))
            {
                let slowo = slowo.trim_matches('.');
                if let Some((lokal, domena)) = slowo.split_once('@')
                    && !lokal.is_empty()
                    && domena.contains('.')
                    && !slowo.contains("2x")
                    && !slowo.ends_with(".png")
                {
                    let e = slowo.to_lowercase();
                    if !wynik.contains(&e) {
                        wynik.push(e);
                    }
                }
            }
            Ok(wynik)
        }

        fn telefony(&self, tekst: &str) -> Result<Vec<String>, BladLowcy> {
            let mut wynik = Vec::new();
            let znaki: Vec<char> = tekst.chars().collect();
            let mut i = 0;
            while i < znaki.len() {
                let mut j = i;
                let mut cyfry = String::new();
                while j < znaki.len() {
                    let c = znaki[j];
                    if c.is_ascii_digit() {
                        cyfry.push(c);
                        j += 1;
                    } else if matches!(c, ' ' | '-' | '+' | '(' | ')')
                        && !cyfry.is_empty()
                        && j + 1 < znaki.len()
                        && znaki[j + 1].is_ascii_digit()
                    {
                        j += 1;
                    } else {
                        break;
                    }
                }
                if cyfry.len() == 11 && cyfry.starts_with("48") {
                    cyfry = cyfry[2..].to_owned();
                }
                if cyfry.len() == 9 && cyfry.chars().next().is_some_and(|c| c != '0') {
                    let num = format!("+48 {} {} {}", &cyfry[0..3], &cyfry[3..6], &cyfry[6..9]);
                    if !wynik.contains(&num) {
                        wynik.push(num);
                    }
                    i = j;
                } else {
                    i += 1;
                }
            }
            Ok(wynik)
        }

        fn nip(&self, tekst: &str) -> Result<Option<String>, BladLowcy> {
            let cyfry: String = tekst.chars().filter(char::is_ascii_digit).collect();
            if cyfry.len() != 10 {
                return Ok(None);
            }
            let wagi = [6, 5, 7, 2, 3, 4, 5, 6, 7];
            let suma: i64 = cyfry
                .chars()
                .take(9)
                .zip(wagi)
                .map(|(c, w)| c.to_digit(10).unwrap_or(0) as i64 * w)
                .sum();
            let ostatnia = cyfry.chars().nth(9).and_then(|c| c.to_digit(10)).unwrap_or(0) as i64;
            Ok((suma % 11 == ostatnia).then_some(cyfry))
        }

        fn typ_emaila(&self, email: &str) -> Result<String, BladLowcy> {
            let email = email.to_lowercase();
            let (lokal, domena) = email.split_once('@').unwrap_or(("", ""));
            let lokal = lokal
                .trim_end_matches(|c: char| c.is_ascii_digit() || matches!(c, '.' | '_' | '-'))
                .to_owned();
            let wynik = if domena == "gmail.com" {
                "osobowy"
            } else if matches!(lokal.as_str(), "biuro" | "kontakt" | "info") {
                "ogolny"
            } else if matches!(lokal.as_str(), "sprzedaz" | "hr" | "kariera") {
                "rolowy"
            } else {
                "osobowy"
            };
            Ok(wynik.to_owned())
        }

        fn odslon(&self, tekst: &str) -> Result<String, BladLowcy> {
            Ok(tekst.replace(" [at] ", "@").replace(" [dot] ", "."))
        }
    }

    impl FakeLowca {
        fn z_odpowiedziami(odpowiedzi: &[(&str, i64, &str)]) -> Self {
            let mut f = FakeLowca::nowy();
            for (url, kod, tresc) in odpowiedzi {
                f.odpowiedzi.insert((*url).to_owned(), Ok((*kod, (*tresc).to_owned())));
            }
            f
        }
    }

    #[derive(Default)]
    struct Bufor(RefCell<Vec<(bool, String)>>);

    impl Wyjscie for Bufor {
        fn linia(&self, blad: bool, tekst: &str) -> Result<(), BladStrony> {
            self.0.borrow_mut().push((blad, tekst.to_owned()));
            Ok(())
        }
    }

    #[test]
    fn odcisk_kontekst_i_unicode() {
        assert_eq!(odcisk("Łódź 2026"), odcisk("łódź"));
        let tekst = "Żółć przed fraza i po frazie koniec";
        assert_eq!(kontekst(tekst, "fraza", 5), "rzed fraza i po frazie koniec");
        assert_eq!(kontekst(tekst, "brak", 70), "");
        assert_eq!(kontekst("ąę", "ą", 0), "ąę");
    }

    #[test]
    fn html_unescape_pelna_tabela_i_liczby() {
        assert_eq!(
            html_unescape("&amp; &amp &lt; &gt; &quot; &apos; &nbsp;"),
            "& & < > \" ' \u{00a0}"
        );
        assert_eq!(html_unescape("&NotEqualTilde;"), "\u{2242}\u{0338}");
        assert_eq!(html_unescape("&fjlig;"), "fj");
        assert_eq!(html_unescape("&CounterClockwiseContourIntegral;"), "\u{2233}");
        assert_eq!(html_unescape("&nleqq;"), "\u{2266}\u{0338}");
        assert_eq!(html_unescape("&varsubsetneqq;"), "\u{2acb}\u{fe00}");
        assert_eq!(html_unescape("&notit;"), "\u{00ac}it;");
        assert_eq!(html_unescape("&notin"), "\u{00ac}in");
        assert_eq!(html_unescape("&Aogon;&Lstrok;&Zdot;"), "ĄŁŻ");
        assert_eq!(html_unescape("&brak; &ampx"), "&brak; &x");
        assert_eq!(
            html_unescape("&#128;&#x80;&#129;&#x81;"),
            "\u{20ac}\u{20ac}\u{81}\u{81}"
        );
        assert_eq!(
            html_unescape("&#0;&#xD800;&#x110000;&#x10FFFF;"),
            "\u{fffd}\u{fffd}\u{fffd}"
        );
        assert_eq!(html_unescape("&#x1;&#xB;&#x7F;&#x0C;&#x0D;"), "\u{000c}\r");
    }

    #[test]
    fn ladunki_brzegi_cdata_i_zepsuty_rsc() {
        let html = r#"<script type="application/ld+json"><![CDATA[{"name":"X"}]]></script>
            <script>self.__next_f.push([1,"\x"])</script>
            <SCRIPT id="__NEXT_DATA__">{"a":1}</SCRIPT>
            <script>var x = 1</script>"#;
        let l = ladunki(html);
        let skad: Vec<&str> = l.iter().map(|(s, _)| s.as_str()).collect();
        assert_eq!(skad, vec!["json-ld", "next-data"]);
        assert!(matches!(&l[0].1, Value::Object(m) if m["name"] == json!("X")));
        assert_eq!(l[1].1, json!({"a": 1}));
    }

    #[test]
    fn dolacz_ukryte_deduplikuje_i_liczy_nowe() {
        let lowca = FakeLowca::nowy();
        let dane = json!({
            "@type": "Organization",
            "name": "X",
            "email": "biuro@x.pl",
            "telephone": "601 222 333"
        });
        let z = zbierz_ukryte(&dane, "json-ld", &lowca).unwrap();
        let mut wynik = Map::new();
        wynik.insert("emaile".to_owned(), Value::Array(Vec::new()));
        wynik.insert("telefony".to_owned(), Value::Array(Vec::new()));
        wynik.insert("nip".to_owned(), Value::Array(Vec::new()));
        wynik.insert("social".to_owned(), Value::Object(Map::new()));
        wynik.insert("adres".to_owned(), Value::Null);
        wynik.insert("nazwa".to_owned(), Value::Null);
        wynik.insert("ukryte".to_owned(), Value::Array(Vec::new()));
        dolacz_ukryte(&mut wynik, &z, "json-ld", "https://x.pl", &lowca).unwrap();
        dolacz_ukryte(&mut wynik, &z, "json-ld", "https://x.pl", &lowca).unwrap();
        assert_eq!(wynik["emaile"].as_array().unwrap().len(), 1);
        assert_eq!(wynik["telefony"].as_array().unwrap().len(), 1);
        assert_eq!(wynik["ukryte"][0]["pola"], json!(["e-mail", "nazwa", "telefon"]));
        assert_eq!(wynik["ukryte"][0]["nowe"], json!(3));
        assert_eq!(wynik["ukryte"][1]["nowe"], json!(0));
    }

    #[test]
    fn zbierz_ukryte_nuxt_poza_zakresem_i_ujemny_indeks() {
        let lowca = FakeLowca::nowy();
        let dane = json!([
            {"telefon": 1, "zly": 99, "ujemny": -1, "float": 4},
            "512 345 678",
            true,
            "x"
        ]);
        let z = zbierz_ukryte(&dane, "nuxt", &lowca).unwrap();
        assert_eq!(z.telefony, vec!["+48 512 345 678".to_owned()]);
        assert!(z.emaile.is_empty() && z.nip.is_empty());
    }

    #[test]
    fn robots_reguly_i_puste_disallow() {
        let r = Robots::z_linii([
            "User-agent: *",
            "Disallow: /panel",
            "Allow: /panel/ok",
            "",
            "User-agent: inny",
            "Disallow: /",
        ]);
        let ua = "Mozilla/5.0 (compatible; jarvo-lowca/1.0)";
        assert!(!r.can_fetch(ua, "https://firma.pl/panel/x"));
        assert!(!r.can_fetch(ua, "https://firma.pl/panel/ok"));
        assert!(r.can_fetch(ua, "https://firma.pl/kontakt"));
        let allow_pierwszy = Robots::z_linii(["User-agent: *", "Allow: /panel/ok", "Disallow: /panel"]);
        assert!(allow_pierwszy.can_fetch(ua, "https://firma.pl/panel/ok"));
        let puste = Robots::z_linii(["User-agent: *", "Disallow:"]);
        assert!(puste.can_fetch(ua, "https://firma.pl/cokolwiek"));
        let pusty = Robots::z_linii(Vec::<&str>::new());
        assert!(pusty.can_fetch(ua, "https://firma.pl/"));
    }

    #[test]
    fn robots_metody_i_parsowanie_kolejne() {
        let mut r = Robots::nowy();
        assert!(!r.can_fetch("*", "https://x.pl/"));
        assert_eq!(r.mtime(), 0.0);
        assert_eq!(r.crawl_delay("*"), None);
        assert_eq!(r.request_rate("*"), None);
        assert_eq!(r.site_maps(), None);
        r.parsuj_linie([
            "User-agent: *",
            "Crawl-delay: 5",
            "Request-rate: 2/10",
            "Disallow: /panel",
            "Sitemap: https://x.pl/sitemap.xml",
        ]);
        assert!(r.mtime() > 0.0);
        assert!(!r.can_fetch("jarvo-lowca/1.0", "https://x.pl/panel/a"));
        assert!(r.can_fetch("jarvo-lowca/1.0", "https://x.pl/"));
        assert_eq!(r.crawl_delay("jarvo-lowca/1.0"), Some(5));
        assert_eq!(r.request_rate("jarvo-lowca/1.0"), Some((2, 10)));
        assert_eq!(
            r.site_maps().map(|s| s.to_vec()),
            Some(vec!["https://x.pl/sitemap.xml".to_owned()])
        );
        assert_eq!(
            r.to_string(),
            "User-agent: *\nCrawl-delay: 5\nRequest-rate: 2/10\nDisallow: /panel"
        );
        r.parsuj_linie(["User-agent: inny", "Disallow: /x"]);
        assert!(!r.can_fetch("inny/2.0", "https://x.pl/x"));
        assert!(r.can_fetch("jarvo-lowca/1.0", "https://x.pl/x"));
    }

    #[test]
    fn kontakt_limit_stron_zero_i_ujemny() {
        let lowca = FakeLowca::nowy();
        for limit in [0, -2] {
            let w = kontakt("https://x.pl", limit, None, &lowca, &mut || Ok(())).unwrap();
            assert_eq!(w["strony"], json!([]));
            assert!(w["odcisk"].is_null());
        }
        let w = kontakt(
            "https://x.pl",
            8,
            Some("<html><title>X</title></html>"),
            &lowca,
            &mut || Ok(()),
        )
        .unwrap();
        assert_eq!(w["odczyt"], json!("camoufox"));
        assert_eq!(w["strony"], json!(["https://x.pl"]));
    }

    #[test]
    fn kontakt_lapie_connection_error_i_przerywanie() {
        let mut lowca = FakeLowca::nowy();
        lowca.odpowiedzi.insert(
            "https://firma.pl/robots.txt".to_owned(),
            Ok((200, "User-agent: *\n".to_owned())),
        );
        lowca.odpowiedzi.insert(
            "https://firma.pl".to_owned(),
            Err(BladLowcy::Polaczenie("https://firma.pl: timeout".to_owned())),
        );
        let w = kontakt("firma.pl", 1, None, &lowca, &mut || Ok(())).unwrap();
        assert_eq!(w["strony"], json!([]));
        assert_eq!(w["bledy"], json!(["https://firma.pl: timeout"]));
        let mut licznik = 0;
        let blad = kontakt("firma.pl", 1, None, &lowca, &mut || {
            licznik += 1;
            Err(io::Error::new(io::ErrorKind::Interrupted, "ctrl+c"))
        })
        .unwrap_err();
        assert!(matches!(blad, BladStrony::Przerwanie(_)));
        assert_eq!(licznik, 1);
    }

    #[test]
    fn blokada_z_robots_i_glownej_jest_stopem() {
        let mut lowca = FakeLowca::nowy();
        lowca.odpowiedzi.insert(
            "https://firma.pl/robots.txt".to_owned(),
            Ok((200, "User-agent: *\n".to_owned())),
        );
        lowca.odpowiedzi.insert(
            "https://firma.pl".to_owned(),
            Err(BladLowcy::Blokada(
                "firma.pl odmówił (403); nie obchodzimy ochrony".to_owned(),
            )),
        );
        let blad = kontakt("firma.pl", 1, None, &lowca, &mut || Ok(())).unwrap_err();
        assert!(matches!(blad, BladStrony::Blokada(_)));
        let buf = Bufor::default();
        let wynik = main_cli(
            &["kontakt".to_owned(), "firma.pl".to_owned()],
            "strona.py",
            &lowca,
            &buf,
            &mut || Ok(()),
        )
        .unwrap();
        assert!(matches!(wynik, WynikMain::Kod(3)));
        assert!(buf.0.borrow()[0].0);
        assert_eq!(
            buf.0.borrow()[0].1,
            "✗ blokada: firma.pl odmówił (403); nie obchodzimy ochrony"
        );
    }

    #[test]
    fn cli_help_bledy_i_zmiana_bazy() {
        let lowca = FakeLowca::nowy();
        let buf = Bufor::default();
        let pomoc = main_cli(&["--help".to_owned()], "strona.py", &lowca, &buf, &mut || Ok(())).unwrap();
        match pomoc {
            WynikMain::Pomoc(tekst) => {
                assert!(tekst.starts_with("usage: strona.py [-h] {kontakt,zmiana} ...\n"));
                assert!(tekst.ends_with("  -h, --help        show this help message and exit\n"));
            }
            inne => panic!("oczekiwano pomocy, było {inne:?}"),
        }
        let blad = main_cli(&["kontakt".to_owned()], "strona.py", &lowca, &buf, &mut || Ok(())).unwrap();
        match blad {
            WynikMain::BladArgumentow(tekst) => {
                assert!(tekst.ends_with("strona.py kontakt: error: the following arguments are required: url\n"));
                assert!(tekst.contains("usage: strona.py kontakt [-h] [--max-stron MAX_STRON] [--json] [--z-html PLIK]\n                         url\n"));
            }
            inne => panic!("oczekiwano błędu, było {inne:?}"),
        }
        let wynik = main_cli(
            &[
                "kontakt".to_owned(),
                "https://firma.pl".to_owned(),
                "--z-html".to_owned(),
            ],
            "strona.py",
            &lowca,
            &buf,
            &mut || Ok(()),
        )
        .unwrap();
        match wynik {
            WynikMain::BladArgumentow(t) => assert!(t.contains("argument --z-html: expected one argument")),
            inne => panic!("oczekiwano błędu argumentu, było {inne:?}"),
        }
        let wynik = main_cli(
            &[
                "kontakt".to_owned(),
                "https://firma.pl".to_owned(),
                "--max-stron".to_owned(),
                "--json".to_owned(),
            ],
            "strona.py",
            &lowca,
            &buf,
            &mut || Ok(()),
        )
        .unwrap();
        match wynik {
            WynikMain::BladArgumentow(t) => assert!(t.contains("argument --max-stron: expected one argument")),
            inne => panic!("oczekiwano błędu argumentu, było {inne:?}"),
        }
        let wynik = main_cli(
            &[
                "kontakt".to_owned(),
                "https://firma.pl".to_owned(),
                "--json=foo".to_owned(),
            ],
            "strona.py",
            &lowca,
            &buf,
            &mut || Ok(()),
        )
        .unwrap();
        match wynik {
            WynikMain::BladArgumentow(t) => {
                assert!(t.contains("argument --json: ignored explicit argument 'foo'"))
            }
            inne => panic!("oczekiwano błędu argumentu, było {inne:?}"),
        }
        let t = Katalog::nowy();
        let baza = t.sciezka().join("out").join("strony.json");
        let wynik = main_cli(
            &[
                "zmiana".to_owned(),
                "https://firma.pl".to_owned(),
                "--baza".to_owned(),
                baza.to_string_lossy().into_owned(),
                "--z-html".to_owned(),
            ],
            "strona.py",
            &lowca,
            &buf,
            &mut || Ok(()),
        )
        .unwrap();
        match wynik {
            WynikMain::BladArgumentow(t) => assert!(t.contains("unrecognized arguments: --z-html")),
            inne => panic!("oczekiwano błędu argumentu, było {inne:?}"),
        }
    }

    #[test]
    fn cli_zmiana_zapisuje_baze_z_kolejnoscia_kluczy() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("out").join("strony.json");
        let html = "<html><head><title>Firma</title></head><body>NIP: 525-000-02-51</body></html>";
        let lowca = FakeLowca::z_odpowiedziami(&[
            ("https://firma.pl/robots.txt", 200, "User-agent: *\n"),
            ("https://firma.pl", 200, html),
        ]);
        let buf = Bufor::default();
        let wynik = main_cli(
            &[
                "zmiana".to_owned(),
                "https://firma.pl".to_owned(),
                "--baza".to_owned(),
                baza.to_string_lossy().into_owned(),
            ],
            "strona.py",
            &lowca,
            &buf,
            &mut || Ok(()),
        )
        .unwrap();
        assert!(matches!(wynik, WynikMain::Kod(0)));
        let tekst = fs::read_to_string(&baza).unwrap();
        let nl = if cfg!(windows) { "\r\n" } else { "\n" };
        assert!(tekst.starts_with(&format!("{{{nl} \"firma.pl\": \"")));
        let linia = &buf.0.borrow()[0].1;
        assert!(linia.starts_with(r#"{"domena": "firma.pl""#));
        assert!(linia.contains("\"stan\": \"pierwszy odczyt (baza)\""));
        assert!(linia.contains("\"poprzedni\": null"));
    }

    #[cfg(unix)]
    #[test]
    fn zapis_bazy_przez_dowiazanie_i_prawa() {
        use std::os::unix::fs::{PermissionsExt, symlink};

        let t = Katalog::nowy();
        let cel = t.sciezka().join("cel.json");
        fs::write(&cel, "stare").unwrap();
        fs::set_permissions(&cel, fs::Permissions::from_mode(0o640)).unwrap();
        let link = t.sciezka().join("baza.json");
        symlink(&cel, &link).unwrap();
        zapisz_tekst_python(&link, "nowe\n").unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        assert_eq!(fs::read_to_string(&cel).unwrap(), "nowe\n");
        assert_eq!(fs::metadata(&cel).unwrap().permissions().mode() & 0o777, 0o640);
        let katalog = t.sciezka().join("katalog");
        fs::create_dir(&katalog).unwrap();
        let blad = zapisz_tekst_python(&katalog, "x").unwrap_err();
        assert!(matches!(blad, Blad::System { zrodlo, .. } if zrodlo.raw_os_error() == Some(libc::EISDIR)));
    }
}
