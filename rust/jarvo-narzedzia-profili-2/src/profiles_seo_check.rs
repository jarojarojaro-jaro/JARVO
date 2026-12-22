//! Kontrola SEO on-page, „head” i widoczności: jedna strona albo cały build (tylko biblioteka standardowa).
//!
//! Logika modułu `profiles/jarvo-web/scripts/seo_check.py` bez Pythona: parser HTML, ocena sekcji `head`, `icons`,
//! `og`, `jsonld`, `content` i `crawl`, kontrola katalogu buildu oraz CLI. Wiązanie:
//! `rust/jarvo-py/src/profiles_seo_check.rs`.

use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value};
use url::Url;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::przenosne::{self, nowe_linie};
use jarvo_fundament::skrot::hex;
use jarvo_fundament::system;

/// Opis modułu z `profiles/jarvo-web/scripts/seo_check.py` (treść pomocy CLI).
pub const OPIS_MODULU: &str = r#"Kontrola SEO on-page, „head” i widoczności: jedna strona albo cały build (tylko biblioteka standardowa).

    python3 seo_check.py <url|plik.html> [--json] [--base-url https://domena.pl] [--podglad]
    python3 seo_check.py --dir dist [--base-url https://domena.pl] [--json]

Jedna strona, sekcje:
  head     title, description, canonical (bezwzględny, ten sam host co strona), lang, viewport, noindex,
  icons    favicon, apple-touch-icon, manifest, theme-color,
  og       og:title/description/image/url/type, twitter:card; obraz OG: bezwzględny URL, HTTP 200, image/*,
           wymiary 1200×630 (z nagłówka PNG/JPEG/WebP/GIF),
  jsonld   typy i poprawność składni,
  content  jeden H1, nagłówki po kolei, landmarki (jeden <main>, <header>, <nav>, <footer>), alt (bez alt
           i alt="TODO" = błąd, alt="" dla ozdobników jest dobry), wymiary obrazów, linki wewnętrzne, czyste adresy,
  crawl    robots.txt, sitemap, /llms.txt, strona 404 (losowy adres musi dać HTTP 404, 200 = „soft 404”), hreflang.
Sieć (crawl i pobranie obrazu OG) tylko dla adresu http(s) albo z --base-url; plik bez --base-url: bez sieci.

--podglad   adres podglądu (localhost, tymczasowy link): noindex i canonical na domenie produkcyjnej to tylko
            info, obraz OG z domeny produkcyjnej sprawdzany pod tą samą ścieżką na adresie podglądu.
--dir       katalog buildu (np. dist): każda strona **/*.html jak wyżej (bez sieci), do tego duplikaty title,
            description i canonical między stronami (404.html pominięta), pliki 404.html, robots.txt, llms.txt
            i sitemap w katalogu, obraz OG z og:image w katalogu (istnieje, wymiary), strony poza sitemapą.
            --base-url = adres produkcyjny (`site` z astro.config): canonical musi wskazywać ten host.

Każda sekcja: errors/warnings/info; summary: liczba błędów i ostrzeżeń. Kod wyjścia 1, gdy są błędy.
"#;

pub const UA: &str = "Mozilla/5.0 jarvo-web-seo-check/1.1";
pub const SEKCJE: [&str; 6] = ["head", "icons", "og", "jsonld", "content", "crawl"];
pub const OG_ROZMIAR: (u32, u32) = (1200, 630);
/// landmark: tag HTML i odpowiadająca mu rola ARIA
pub const LANDMARKI: [(&str, &str); 4] = [
    ("header", "banner"),
    ("nav", "navigation"),
    ("main", "main"),
    ("footer", "contentinfo"),
];
pub const ALT_OGOLNE: [&str; 11] = [
    "obraz",
    "obrazek",
    "zdjęcie",
    "zdjecie",
    "grafika",
    "foto",
    "image",
    "img",
    "photo",
    "picture",
    "placeholder",
];
pub const POZIOM: [(&str, &str); 3] = [("errors", "ERROR"), ("warnings", "WARNING"), ("info", "INFO")];
pub const BEZ_SIECI: &str = "robots.txt, sitemap, llms.txt, strona 404 i obraz OG nie sprawdzone (plik bez sieci): \
                             podaj adres http(s), --base-url albo --dir";

/// Poziom komunikatu w sekcji raportu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Poziom {
    Errors,
    Warnings,
    Info,
}

impl Poziom {
    pub fn klucz(self) -> &'static str {
        match self {
            Poziom::Errors => "errors",
            Poziom::Warnings => "warnings",
            Poziom::Info => "info",
        }
    }

    pub fn nazwa(self) -> &'static str {
        match self {
            Poziom::Errors => "ERROR",
            Poziom::Warnings => "WARNING",
            Poziom::Info => "INFO",
        }
    }
}

/// Błąd operacji SEO: błąd rdzenia, przerwanie sygnałem albo błąd wywołania zwrotnego Pythona.
#[derive(Debug)]
pub enum BladSeo {
    /// Błąd rdzenia (`OSError`, `ValueError`, `TypeError`, `KeyError`).
    Rdzen(Blad),
    /// Przerwanie sygnałem Pythona (`KeyboardInterrupt`).
    Przerwanie(io::Error),
    /// Błąd wywołania zwrotnego Pythona; wiązanie podnosi zapamiętany wyjątek.
    Python,
}

impl From<Blad> for BladSeo {
    fn from(blad: Blad) -> Self {
        BladSeo::Rdzen(blad)
    }
}

impl fmt::Display for BladSeo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BladSeo::Rdzen(blad) => write!(f, "{blad}"),
            BladSeo::Przerwanie(blad) => write!(f, "{blad}"),
            BladSeo::Python => Ok(()),
        }
    }
}

impl std::error::Error for BladSeo {}

/// Wynik `main`: wydruk z kodem wyjścia, pomoc CLI albo błąd argumentów (jak `SystemExit` w argparse).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikMain {
    /// Tekst na stdout i kod wyjścia 0 albo 1.
    Wynik { tekst: String, kod: i32 },
    /// Pomoc na stdout i `SystemExit(0)`.
    Pomoc(String),
    /// Błąd argumentów na stderr i `SystemExit(2)`.
    BladArgumentow(String),
}

#[derive(Debug, Clone, Default)]
struct Wiadomosci {
    errors: Vec<String>,
    warnings: Vec<String>,
    info: Vec<String>,
}

impl Wiadomosci {
    fn dodaj(&mut self, poziom: Poziom, tekst: impl Into<String>) {
        match poziom {
            Poziom::Errors => self.errors.push(tekst.into()),
            Poziom::Warnings => self.warnings.push(tekst.into()),
            Poziom::Info => self.info.push(tekst.into()),
        }
    }

    fn do_wartosci(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert(
            "errors".to_owned(),
            Value::Array(self.errors.iter().cloned().map(Value::String).collect()),
        );
        mapa.insert(
            "warnings".to_owned(),
            Value::Array(self.warnings.iter().cloned().map(Value::String).collect()),
        );
        mapa.insert(
            "info".to_owned(),
            Value::Array(self.info.iter().cloned().map(Value::String).collect()),
        );
        Value::Object(mapa)
    }
}

#[derive(Debug, Clone, Default)]
struct Sekcje {
    head: Wiadomosci,
    icons: Wiadomosci,
    og: Wiadomosci,
    jsonld: Wiadomosci,
    content: Wiadomosci,
    crawl: Wiadomosci,
}

impl Sekcje {
    fn sekcja(&self, nazwa: &str) -> &Wiadomosci {
        match nazwa {
            "head" => &self.head,
            "icons" => &self.icons,
            "og" => &self.og,
            "jsonld" => &self.jsonld,
            "content" => &self.content,
            "crawl" => &self.crawl,
            _ => unreachable!("nieznana sekcja"),
        }
    }

    fn podsumuj(&self) -> (usize, usize) {
        let mut errors = 0;
        let mut warnings = 0;
        for nazwa in SEKCJE {
            let w = self.sekcja(nazwa);
            errors += w.errors.len();
            warnings += w.warnings.len();
        }
        (errors, warnings)
    }

    fn wypelnij_mape(&self, mapa: &mut Map<String, Value>) {
        for nazwa in SEKCJE {
            mapa.insert(nazwa.to_owned(), self.sekcja(nazwa).do_wartosci());
        }
        let (errors, warnings) = self.podsumuj();
        let mut summary = Map::new();
        summary.insert("errors".to_owned(), Value::from(errors));
        summary.insert("warnings".to_owned(), Value::from(warnings));
        mapa.insert("summary".to_owned(), Value::Object(summary));
    }

    fn do_wartosci(&self) -> Value {
        let mut mapa = Map::new();
        self.wypelnij_mape(&mut mapa);
        Value::Object(mapa)
    }
}

/// Sparsowana strona z `PageParser`: atrybuty znaczników i zebrane dane.
#[derive(Debug, Clone, Default)]
pub struct Strona {
    pub meta: Vec<Map<String, Value>>,
    pub links: Vec<Map<String, Value>>,
    pub scripts_ld: Vec<String>,
    pub imgs: Vec<Map<String, Value>>,
    pub anchors: Vec<String>,
    pub headings: Vec<(String, String)>,
    pub html_attrs: Map<String, Value>,
    pub title: String,
    landmarki: Vec<(&'static str, usize)>,
    svg: usize,
    in_title: bool,
    in_ld: bool,
    ld_buf: Vec<String>,
    heading: Option<String>,
    heading_buf: Vec<String>,
}

impl Strona {
    fn inkrementuj_landmark(&mut self, tag: &'static str) {
        if let Some((_, liczba)) = self.landmarki.iter_mut().find(|(nazwa, _)| *nazwa == tag) {
            *liczba += 1;
        } else {
            self.landmarki.push((tag, 1));
        }
    }

    pub fn licznik_landmarku(&self, tag: &str) -> usize {
        self.landmarki
            .iter()
            .find(|(nazwa, _)| *nazwa == tag)
            .map_or(0, |(_, liczba)| *liczba)
    }

    pub fn liczniki_landmarkow(&self) -> Vec<(&'static str, usize)> {
        self.landmarki.clone()
    }

    pub fn handle_starttag(&mut self, tag: &str, attrs: &[(String, Option<String>)]) {
        let mut a = Map::new();
        for (klucz, wartosc) in attrs {
            a.insert(klucz.to_lowercase(), Value::String(wartosc.clone().unwrap_or_default()));
        }
        let rola = a.get("role").and_then(Value::as_str).unwrap_or("").to_lowercase();
        if let Some((nazwa, _)) = LANDMARKI.iter().find(|(nazwa, _)| *nazwa == tag) {
            self.inkrementuj_landmark(nazwa);
        } else if let Some((nazwa, _)) = LANDMARKI.iter().find(|(_, rola_lm)| *rola_lm == rola) {
            self.inkrementuj_landmark(nazwa);
        }
        if tag == "svg" {
            self.svg += 1;
        }
        if tag == "html" {
            self.html_attrs = a;
        } else if tag == "title" {
            self.in_title = self.svg == 0;
        } else if tag == "meta" {
            self.meta.push(a);
        } else if tag == "link" {
            self.links.push(a);
        } else if tag == "script"
            && a.get("type").and_then(Value::as_str).unwrap_or("").to_lowercase() == "application/ld+json"
        {
            self.in_ld = true;
            self.ld_buf.clear();
        } else if tag == "img" {
            self.imgs.push(a);
        } else if tag == "a" && a.get("href").and_then(Value::as_str).is_some_and(|s| !s.is_empty()) {
            self.anchors
                .push(a.get("href").and_then(Value::as_str).unwrap_or("").to_owned());
        } else if matches!(tag, "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
            self.heading = Some(tag.to_owned());
            self.heading_buf.clear();
        }
    }

    pub fn handle_endtag(&mut self, tag: &str) {
        if tag == "svg" {
            self.svg = self.svg.saturating_sub(1);
        } else if tag == "title" {
            self.in_title = false;
        } else if tag == "script" && self.in_ld {
            self.scripts_ld.push(self.ld_buf.concat());
            self.in_ld = false;
        } else if self.heading.as_deref() == Some(tag) {
            let tekst = self.heading_buf.concat();
            let tekst = system::py_split(&tekst).collect::<Vec<_>>().join(" ");
            self.headings.push((tag.to_owned(), tekst));
            self.heading = None;
        }
    }

    pub fn handle_data(&mut self, data: &str) {
        if self.in_title {
            self.title.push_str(data);
        }
        if self.in_ld {
            self.ld_buf.push(data.to_owned());
        }
        if self.heading.is_some() {
            self.heading_buf.push(data.to_owned());
        }
    }

    pub fn meta_content(&self, key: &str, attr: &str) -> Option<Value> {
        for m in &self.meta {
            let wartosc = m.get(attr).and_then(Value::as_str).unwrap_or("");
            if wartosc.to_lowercase() == key.to_lowercase() {
                return m.get("content").cloned();
            }
        }
        None
    }

    fn meta_tekst(&self, key: &str, attr: &str) -> Option<String> {
        self.meta_content(key, attr).and_then(|v| v.as_str().map(str::to_owned))
    }

    pub fn has_link(&self, rel: &str) -> Option<&Map<String, Value>> {
        for link in &self.links {
            let rels = link.get("rel").and_then(Value::as_str).unwrap_or("").to_lowercase();
            if system::py_split(&rels).any(|czesc| czesc == rel) {
                return Some(link);
            }
        }
        None
    }

    pub fn canonical_of(&self) -> String {
        let href = self
            .has_link("canonical")
            .and_then(|link| link.get("href"))
            .and_then(Value::as_str)
            .unwrap_or("");
        system::py_strip(href).to_owned()
    }

    fn meta_refresh(&self) -> bool {
        self.meta
            .iter()
            .any(|m| m.get("http-equiv").and_then(Value::as_str).unwrap_or("").to_lowercase() == "refresh")
    }

    fn hreflangi(&self) -> Vec<String> {
        let mut wynik = Vec::new();
        for link in &self.links {
            let rel = link.get("rel").and_then(Value::as_str).unwrap_or("").to_lowercase();
            if rel == "alternate"
                && let Some(hreflang) = link.get("hreflang").and_then(Value::as_str)
                && !hreflang.is_empty()
            {
                wynik.push(hreflang.to_owned());
            }
        }
        wynik
    }
}

/// Zdarzenie parsera HTML przekazywane do `PageParser` (także podklas w Pythonie).
#[derive(Debug, Clone)]
pub enum Zdarzenie {
    Start {
        tag: String,
        atrybuty: Vec<(String, Option<String>)>,
        samozamykajacy: bool,
    },
    End(String),
    Data(String),
}

pub(crate) enum WynikStart {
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

/// Parser HTML przyrostowy jak `html.parser.HTMLParser(convert_charrefs=True)` dla potrzeb `PageParser`.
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
                            unescape_html(tekst)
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
                            unescape_html(tekst)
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
                        wyjscie.push(Zdarzenie::Data(unescape_html(reszta)));
                    }
                    pos = len;
                }
                break;
            };
            let j = pos + lt;
            if j > pos {
                wyjscie.push(Zdarzenie::Data(unescape_html(&self.bufor[pos..j])));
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

fn czy_spacja_html(b: u8) -> bool {
    matches!(b, b'\t' | b'\n' | b'\r' | 0x0c | b' ')
}

pub(crate) fn cdata_dla(tag: &str) -> Option<bool> {
    match tag {
        "script" | "style" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext" => Some(false),
        "title" | "textarea" => Some(true),
        _ => None,
    }
}

pub(crate) fn nazwa_endtagu(bufor: &str, start: usize, gt: usize) -> String {
    let b = bufor.as_bytes();
    let mut i = start + 2;
    while i < gt && !czy_spacja_html(b[i]) && b[i] != b'/' && b[i] != b'>' {
        i += 1;
    }
    bufor[start + 2..i].to_lowercase()
}

pub(crate) fn znajdz_koniec_cdata(bufor: &str, pos: usize, tag: &str) -> Option<usize> {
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

pub(crate) fn czekaj_na_encje(reszta: &str) -> bool {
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

pub(crate) fn znajdz_koniec_komentarza(bufor: &str, pos: usize) -> Option<usize> {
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
                wartosc = Some(unescape_attr(raw));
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
                wartosc = Some(unescape_attr(raw));
            }
        }
        atrybuty.push((nazwa, wartosc));
        if i >= len {
            return None;
        }
    }
}

/// Sparsowana strona razem ze stanem parsera (do dalszego `feed`).
#[derive(Debug, Clone, Default)]
pub struct StronaParsera {
    pub strona: Strona,
    pub parser: ParserHtml,
}

impl StronaParsera {
    pub fn nowy() -> Self {
        Self::default()
    }

    pub fn zastosuj(&mut self, zdarzenie: Zdarzenie) {
        match zdarzenie {
            Zdarzenie::Start {
                tag,
                atrybuty,
                samozamykajacy,
            } => {
                self.strona.handle_starttag(&tag, &atrybuty);
                if samozamykajacy {
                    self.strona.handle_endtag(&tag);
                }
            }
            Zdarzenie::End(tag) => self.strona.handle_endtag(&tag),
            Zdarzenie::Data(dane) => self.strona.handle_data(&dane),
        }
    }

    pub fn wczytaj(&mut self, dane: &str, koniec: bool) {
        let zdarzenia = self.parser.zdarzenia(dane, koniec);
        for zdarzenie in zdarzenia {
            self.zastosuj(zdarzenie);
        }
    }
}

/// Encje HTML5 używane przez `html.unescape` (nazwa, znak).
const ENCJE_HTML5: [(&str, &str); 409] = [
    ("AElig", "Æ"),
    ("AElig;", "Æ"),
    ("Aacute", "Á"),
    ("Aacute;", "Á"),
    ("Acirc", "Â"),
    ("Acirc;", "Â"),
    ("Agrave", "À"),
    ("Agrave;", "À"),
    ("Alpha;", "Α"),
    ("Amacr;", "Ā"),
    ("Aogon;", "Ą"),
    ("Aring", "Å"),
    ("Aring;", "Å"),
    ("Atilde", "Ã"),
    ("Atilde;", "Ã"),
    ("Auml", "Ä"),
    ("Auml;", "Ä"),
    ("Beta;", "Β"),
    ("Cacute;", "Ć"),
    ("Ccaron;", "Č"),
    ("Ccedil", "Ç"),
    ("Ccedil;", "Ç"),
    ("Chi;", "Χ"),
    ("Dagger;", "‡"),
    ("Delta;", "Δ"),
    ("Dstrok;", "Đ"),
    ("ETH", "Ð"),
    ("ETH;", "Ð"),
    ("Eacute", "É"),
    ("Eacute;", "É"),
    ("Ecaron;", "Ě"),
    ("Ecirc", "Ê"),
    ("Ecirc;", "Ê"),
    ("Egrave", "È"),
    ("Egrave;", "È"),
    ("Emacr;", "Ē"),
    ("Eogon;", "Ę"),
    ("Epsilon;", "Ε"),
    ("Eta;", "Η"),
    ("Euml", "Ë"),
    ("Euml;", "Ë"),
    ("Gamma;", "Γ"),
    ("Gcedil;", "Ģ"),
    ("Iacute", "Í"),
    ("Iacute;", "Í"),
    ("Icirc", "Î"),
    ("Icirc;", "Î"),
    ("Igrave", "Ì"),
    ("Igrave;", "Ì"),
    ("Imacr;", "Ī"),
    ("Iota;", "Ι"),
    ("Iuml", "Ï"),
    ("Iuml;", "Ï"),
    ("Kappa;", "Κ"),
    ("Kcedil;", "Ķ"),
    ("Lambda;", "Λ"),
    ("Lcedil;", "Ļ"),
    ("Lstrok;", "Ł"),
    ("Mu;", "Μ"),
    ("Nacute;", "Ń"),
    ("Ncedil;", "Ņ"),
    ("Ntilde", "Ñ"),
    ("Ntilde;", "Ñ"),
    ("Nu;", "Ν"),
    ("OElig;", "Œ"),
    ("Oacute", "Ó"),
    ("Oacute;", "Ó"),
    ("Ocirc", "Ô"),
    ("Ocirc;", "Ô"),
    ("Odblac;", "Ő"),
    ("Ograve", "Ò"),
    ("Ograve;", "Ò"),
    ("Omacr;", "Ō"),
    ("Omega;", "Ω"),
    ("Omicron;", "Ο"),
    ("Oslash", "Ø"),
    ("Oslash;", "Ø"),
    ("Otilde", "Õ"),
    ("Otilde;", "Õ"),
    ("Ouml", "Ö"),
    ("Ouml;", "Ö"),
    ("Phi;", "Φ"),
    ("Pi;", "Π"),
    ("Prime;", "″"),
    ("Psi;", "Ψ"),
    ("Rcaron;", "Ř"),
    ("Rcedil;", "Ŗ"),
    ("Rho;", "Ρ"),
    ("Sacute;", "Ś"),
    ("Scaron;", "Š"),
    ("Scedil;", "Ş"),
    ("Sigma;", "Σ"),
    ("THORN", "Þ"),
    ("THORN;", "Þ"),
    ("Tau;", "Τ"),
    ("Tcedil;", "Ţ"),
    ("Theta;", "Θ"),
    ("Tstrok;", "Ŧ"),
    ("Uacute", "Ú"),
    ("Uacute;", "Ú"),
    ("Ucirc", "Û"),
    ("Ucirc;", "Û"),
    ("Udblac;", "Ű"),
    ("Ugrave", "Ù"),
    ("Ugrave;", "Ù"),
    ("Umacr;", "Ū"),
    ("Upsilon;", "Υ"),
    ("Uring;", "Ů"),
    ("Uuml", "Ü"),
    ("Uuml;", "Ü"),
    ("Xi;", "Ξ"),
    ("Yacute", "Ý"),
    ("Yacute;", "Ý"),
    ("Yuml;", "Ÿ"),
    ("Zacute;", "Ź"),
    ("Zcaron;", "Ž"),
    ("Zdot;", "Ż"),
    ("Zeta;", "Ζ"),
    ("aacute", "á"),
    ("aacute;", "á"),
    ("acirc", "â"),
    ("acirc;", "â"),
    ("acute", "´"),
    ("acute;", "´"),
    ("aelig", "æ"),
    ("aelig;", "æ"),
    ("agrave", "à"),
    ("agrave;", "à"),
    ("alefsym;", "ℵ"),
    ("alpha;", "α"),
    ("amacr;", "ā"),
    ("amp", "&"),
    ("amp;", "&"),
    ("and;", "∧"),
    ("ang;", "∠"),
    ("aogon;", "ą"),
    ("apos;", "'"),
    ("aring", "å"),
    ("aring;", "å"),
    ("asymp;", "≈"),
    ("atilde", "ã"),
    ("atilde;", "ã"),
    ("auml", "ä"),
    ("auml;", "ä"),
    ("bdquo;", "„"),
    ("beta;", "β"),
    ("brvbar", "¦"),
    ("brvbar;", "¦"),
    ("bull;", "•"),
    ("cacute;", "ć"),
    ("cap;", "∩"),
    ("ccaron;", "č"),
    ("ccedil", "ç"),
    ("ccedil;", "ç"),
    ("cedil", "¸"),
    ("cedil;", "¸"),
    ("cent", "¢"),
    ("cent;", "¢"),
    ("chi;", "χ"),
    ("circ;", "ˆ"),
    ("clubs;", "♣"),
    ("cong;", "≅"),
    ("copy", "©"),
    ("copy;", "©"),
    ("crarr;", "↵"),
    ("cup;", "∪"),
    ("curren", "¤"),
    ("curren;", "¤"),
    ("dArr;", "⇓"),
    ("dagger;", "†"),
    ("darr;", "↓"),
    ("deg", "°"),
    ("deg;", "°"),
    ("delta;", "δ"),
    ("diams;", "♦"),
    ("divide", "÷"),
    ("divide;", "÷"),
    ("dstrok;", "đ"),
    ("eacute", "é"),
    ("eacute;", "é"),
    ("ecaron;", "ě"),
    ("ecirc", "ê"),
    ("ecirc;", "ê"),
    ("egrave", "è"),
    ("egrave;", "è"),
    ("emacr;", "ē"),
    ("empty;", "∅"),
    ("emsp;", "\u{2003}"),
    ("ensp;", "\u{2002}"),
    ("eogon;", "ę"),
    ("epsilon;", "ε"),
    ("equiv;", "≡"),
    ("eta;", "η"),
    ("eth", "ð"),
    ("eth;", "ð"),
    ("euml", "ë"),
    ("euml;", "ë"),
    ("euro;", "€"),
    ("exist;", "∃"),
    ("fnof;", "ƒ"),
    ("forall;", "∀"),
    ("frac12", "½"),
    ("frac12;", "½"),
    ("frac14", "¼"),
    ("frac14;", "¼"),
    ("frac34", "¾"),
    ("frac34;", "¾"),
    ("frasl;", "⁄"),
    ("gamma;", "γ"),
    ("ge;", "≥"),
    ("gt", ">"),
    ("gt;", ">"),
    ("hArr;", "⇔"),
    ("harr;", "↔"),
    ("hearts;", "♥"),
    ("hellip;", "…"),
    ("iacute", "í"),
    ("iacute;", "í"),
    ("icirc", "î"),
    ("icirc;", "î"),
    ("iexcl", "¡"),
    ("iexcl;", "¡"),
    ("igrave", "ì"),
    ("igrave;", "ì"),
    ("imacr;", "ī"),
    ("image;", "ℑ"),
    ("infin;", "∞"),
    ("int;", "∫"),
    ("iota;", "ι"),
    ("iquest", "¿"),
    ("iquest;", "¿"),
    ("isin;", "∈"),
    ("iuml", "ï"),
    ("iuml;", "ï"),
    ("kappa;", "κ"),
    ("kcedil;", "ķ"),
    ("lArr;", "⇐"),
    ("lambda;", "λ"),
    ("lang;", "⟨"),
    ("laquo", "«"),
    ("laquo;", "«"),
    ("larr;", "←"),
    ("lcedil;", "ļ"),
    ("lceil;", "⌈"),
    ("ldquo;", "“"),
    ("le;", "≤"),
    ("lfloor;", "⌊"),
    ("lowast;", "∗"),
    ("loz;", "◊"),
    ("lrm;", "\u{200e}"),
    ("lsaquo;", "‹"),
    ("lsquo;", "‘"),
    ("lt", "<"),
    ("lt;", "<"),
    ("macr", "¯"),
    ("macr;", "¯"),
    ("mdash;", "—"),
    ("micro", "µ"),
    ("micro;", "µ"),
    ("middot", "·"),
    ("middot;", "·"),
    ("minus;", "−"),
    ("mu;", "μ"),
    ("nabla;", "∇"),
    ("nacute;", "ń"),
    ("nbsp", "\u{00a0}"),
    ("nbsp;", "\u{00a0}"),
    ("ncedil;", "ņ"),
    ("ndash;", "–"),
    ("ne;", "≠"),
    ("ni;", "∋"),
    ("not", "¬"),
    ("not;", "¬"),
    ("notin;", "∉"),
    ("nsub;", "⊄"),
    ("ntilde", "ñ"),
    ("ntilde;", "ñ"),
    ("nu;", "ν"),
    ("oacute", "ó"),
    ("oacute;", "ó"),
    ("ocirc", "ô"),
    ("ocirc;", "ô"),
    ("odblac;", "ő"),
    ("oelig;", "œ"),
    ("ograve", "ò"),
    ("ograve;", "ò"),
    ("oline;", "‾"),
    ("omacr;", "ō"),
    ("omega;", "ω"),
    ("omicron;", "ο"),
    ("oplus;", "⊕"),
    ("or;", "∨"),
    ("ordf", "ª"),
    ("ordf;", "ª"),
    ("ordm", "º"),
    ("ordm;", "º"),
    ("oslash", "ø"),
    ("oslash;", "ø"),
    ("otilde", "õ"),
    ("otilde;", "õ"),
    ("otimes;", "⊗"),
    ("ouml", "ö"),
    ("ouml;", "ö"),
    ("para", "¶"),
    ("para;", "¶"),
    ("part;", "∂"),
    ("permil;", "‰"),
    ("perp;", "⊥"),
    ("phi;", "φ"),
    ("pi;", "π"),
    ("piv;", "ϖ"),
    ("plusmn", "±"),
    ("plusmn;", "±"),
    ("pound", "£"),
    ("pound;", "£"),
    ("prime;", "′"),
    ("prod;", "∏"),
    ("prop;", "∝"),
    ("psi;", "ψ"),
    ("quot", "\""),
    ("quot;", "\""),
    ("rArr;", "⇒"),
    ("radic;", "√"),
    ("rang;", "⟩"),
    ("raquo", "»"),
    ("raquo;", "»"),
    ("rarr;", "→"),
    ("rcaron;", "ř"),
    ("rcedil;", "ŗ"),
    ("rceil;", "⌉"),
    ("rdquo;", "”"),
    ("real;", "ℜ"),
    ("reg", "®"),
    ("reg;", "®"),
    ("rfloor;", "⌋"),
    ("rho;", "ρ"),
    ("rlm;", "\u{200f}"),
    ("rsaquo;", "›"),
    ("rsquo;", "’"),
    ("sacute;", "ś"),
    ("sbquo;", "‚"),
    ("scaron;", "š"),
    ("scedil;", "ş"),
    ("sdot;", "⋅"),
    ("sect", "§"),
    ("sect;", "§"),
    ("shy", "\u{ad}"),
    ("shy;", "\u{ad}"),
    ("sigma;", "σ"),
    ("sigmaf;", "ς"),
    ("sim;", "∼"),
    ("spades;", "♠"),
    ("sub;", "⊂"),
    ("sube;", "⊆"),
    ("sum;", "∑"),
    ("sup1", "¹"),
    ("sup1;", "¹"),
    ("sup2", "²"),
    ("sup2;", "²"),
    ("sup3", "³"),
    ("sup3;", "³"),
    ("sup;", "⊃"),
    ("supe;", "⊇"),
    ("szlig", "ß"),
    ("szlig;", "ß"),
    ("tau;", "τ"),
    ("tcedil;", "ţ"),
    ("there4;", "∴"),
    ("theta;", "θ"),
    ("thetasym;", "ϑ"),
    ("thinsp;", "\u{2009}"),
    ("thorn", "þ"),
    ("thorn;", "þ"),
    ("tilde;", "˜"),
    ("times", "×"),
    ("times;", "×"),
    ("trade;", "™"),
    ("tstrok;", "ŧ"),
    ("uArr;", "⇑"),
    ("uacute", "ú"),
    ("uacute;", "ú"),
    ("uarr;", "↑"),
    ("ucirc", "û"),
    ("ucirc;", "û"),
    ("udblac;", "ű"),
    ("ugrave", "ù"),
    ("ugrave;", "ù"),
    ("umacr;", "ū"),
    ("uml", "¨"),
    ("uml;", "¨"),
    ("upsih;", "ϒ"),
    ("upsilon;", "υ"),
    ("uring;", "ů"),
    ("uuml", "ü"),
    ("uuml;", "ü"),
    ("weierp;", "℘"),
    ("xi;", "ξ"),
    ("yacute", "ý"),
    ("yacute;", "ý"),
    ("yen", "¥"),
    ("yen;", "¥"),
    ("yuml", "ÿ"),
    ("yuml;", "ÿ"),
    ("zacute;", "ź"),
    ("zcaron;", "ž"),
    ("zdot;", "ż"),
    ("zeta;", "ζ"),
    ("zwj;", "\u{200d}"),
    ("zwnj;", "\u{200c}"),
];

fn encja(nazwa: &str) -> Option<&'static str> {
    ENCJE_HTML5
        .binary_search_by(|(klucz, _)| klucz.as_bytes().cmp(nazwa.as_bytes()))
        .ok()
        .map(|i| ENCJE_HTML5[i].1)
}

pub(crate) fn znak_z_kodu(num: u32) -> String {
    match num {
        0x00 => return "\u{fffd}".to_owned(),
        0x0d => return "\r".to_owned(),
        0x80 => return "\u{20ac}".to_owned(),
        0x81 => return "\u{81}".to_owned(),
        0x82 => return "\u{201a}".to_owned(),
        0x83 => return "\u{0192}".to_owned(),
        0x84 => return "\u{201e}".to_owned(),
        0x85 => return "\u{2026}".to_owned(),
        0x86 => return "\u{2020}".to_owned(),
        0x87 => return "\u{2021}".to_owned(),
        0x88 => return "\u{02c6}".to_owned(),
        0x89 => return "\u{2030}".to_owned(),
        0x8a => return "\u{0160}".to_owned(),
        0x8b => return "\u{2039}".to_owned(),
        0x8c => return "\u{0152}".to_owned(),
        0x8d => return "\u{8d}".to_owned(),
        0x8e => return "\u{017d}".to_owned(),
        0x8f => return "\u{8f}".to_owned(),
        0x90 => return "\u{90}".to_owned(),
        0x91 => return "\u{2018}".to_owned(),
        0x92 => return "\u{2019}".to_owned(),
        0x93 => return "\u{201c}".to_owned(),
        0x94 => return "\u{201d}".to_owned(),
        0x95 => return "\u{2022}".to_owned(),
        0x96 => return "\u{2013}".to_owned(),
        0x97 => return "\u{2014}".to_owned(),
        0x98 => return "\u{02dc}".to_owned(),
        0x99 => return "\u{2122}".to_owned(),
        0x9a => return "\u{0161}".to_owned(),
        0x9b => return "\u{203a}".to_owned(),
        0x9c => return "\u{0153}".to_owned(),
        0x9d => return "\u{9d}".to_owned(),
        0x9e => return "\u{017e}".to_owned(),
        0x9f => return "\u{0178}".to_owned(),
        _ => {}
    }
    if (0xd800..=0xdfff).contains(&num) || num > 0x10ffff {
        return "\u{fffd}".to_owned();
    }
    let niedozwolony = (0x1..=0x8).contains(&num)
        || num == 0x0b
        || (0x0e..=0x1f).contains(&num)
        || (0x7f..=0x9f).contains(&num)
        || (0xfdd0..=0xfdef).contains(&num)
        || (num & 0xfffe) == 0xfffe;
    if niedozwolony {
        return String::new();
    }
    char::from_u32(num)
        .map(|c| c.to_string())
        .unwrap_or_else(|| "\u{fffd}".to_owned())
}

pub(crate) fn liczba_z_cyfr(cyfry: &str, szesnastkowo: bool) -> Option<u32> {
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
    if let Some(wartosc) = encja(grupa) {
        return Some((1 + i, wartosc.to_owned()));
    }
    let znaki: Vec<char> = grupa.chars().collect();
    for x in (2..znaki.len()).rev() {
        let prefiks: String = znaki[..x].iter().collect();
        if let Some(wartosc) = encja(&prefiks) {
            let reszta_grupy: String = znaki[x..].iter().collect();
            return Some((1 + i, format!("{wartosc}{reszta_grupy}")));
        }
    }
    Some((1 + i, format!("&{grupa}")))
}

fn unescape_html(tekst: &str) -> String {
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

fn dopasuj_attr_charref(tekst: &str, start: usize) -> Option<(usize, String)> {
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
        let koncowka = if matches!(b.get(i), Some(b';' | b'=')) {
            let c = b[i];
            i += 1;
            Some(c)
        } else {
            None
        };
        let num = liczba_z_cyfr(cyfry, szesnastkowo).unwrap_or(u32::MAX);
        let mut wynik = znak_z_kodu(num);
        if koncowka == Some(b'=') {
            wynik.push('=');
        }
        return Some((1 + i, wynik));
    }
    if !b.first().is_some_and(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let mut i = 1;
    while i < b.len() && b[i].is_ascii_alphanumeric() {
        i += 1;
    }
    let koncowka = if matches!(b.get(i), Some(b';' | b'=')) {
        let c = b[i];
        i += 1;
        Some(c)
    } else {
        None
    };
    let nazwa = &reszta[..i - usize::from(koncowka.is_some())];
    if koncowka == Some(b'=') {
        return Some((1 + i, format!("&{nazwa}=")));
    }
    let klucz = match koncowka {
        Some(b';') => format!("{nazwa};"),
        _ => nazwa.to_owned(),
    };
    if let Some(wartosc) = encja(&klucz) {
        return Some((1 + i, wartosc.to_owned()));
    }
    Some((
        1 + i,
        format!("&{nazwa}{}", if koncowka == Some(b';') { ";" } else { "" }),
    ))
}

fn unescape_attr(tekst: &str) -> String {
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
        if let Some((zuzyte, zamiana)) = dopasuj_attr_charref(tekst, i) {
            wyjscie.push_str(&zamiana);
            i += zuzyte;
        } else {
            wyjscie.push('&');
            i += 1;
        }
    }
    wyjscie
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct UrlSplit {
    scheme: String,
    netloc: String,
    path: String,
    query: String,
    fragment: String,
}

fn urlsplit(url: &str) -> UrlSplit {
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
    let mut fragment = String::new();
    if let Some((przed, po)) = reszta.split_once('#') {
        fragment = po.to_owned();
        reszta = przed;
    }
    let mut query = String::new();
    if let Some((przed, po)) = reszta.split_once('?') {
        query = po.to_owned();
        reszta = przed;
    }
    UrlSplit {
        scheme,
        netloc,
        path: reszta.to_owned(),
        query,
        fragment,
    }
}

fn unquote(tekst: &str) -> String {
    if !tekst.contains('%') {
        return tekst.to_owned();
    }
    let mut wyjscie = String::with_capacity(tekst.len());
    let mut biezace = String::new();
    for ch in tekst.chars() {
        if ch.is_ascii() {
            biezace.push(ch);
        } else {
            if !biezace.is_empty() {
                wyjscie.push_str(&unquote_ascii(&biezace));
                biezace.clear();
            }
            wyjscie.push(ch);
        }
    }
    if !biezace.is_empty() {
        wyjscie.push_str(&unquote_ascii(&biezace));
    }
    wyjscie
}

fn unquote_ascii(tekst: &str) -> String {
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

fn trasa(rel: &str) -> String {
    if rel == "index.html" || rel.ends_with("/index.html") {
        format!("/{}", &rel[..rel.len() - "index.html".len()])
    } else {
        format!("/{}", &rel[..rel.len() - ".html".len()])
    }
}

fn normuj(sciezka: &str) -> String {
    let mut s = unquote(sciezka);
    if s.ends_with("index.html") {
        s.truncate(s.len() - "index.html".len());
    } else if s.ends_with(".html") {
        s.truncate(s.len() - ".html".len());
    }
    s.trim_end_matches('/').to_owned()
}

pub fn bezwzgledny(adres: &str) -> bool {
    let reszta = if let Some(r) = adres.strip_prefix("https://") {
        r
    } else if let Some(r) = adres.strip_prefix("http://") {
        r
    } else {
        return false;
    };
    let Some(c) = reszta.chars().next() else {
        return false;
    };
    c != '/' && !c.is_whitespace()
}

pub fn opis(status: i64) -> String {
    if status != 0 {
        format!("HTTP {status}")
    } else {
        "brak odpowiedzi".to_owned()
    }
}

pub fn wymiary_obrazu(b: &[u8]) -> Option<(u32, u32)> {
    let be16 = |i: usize| u16::from_be_bytes([b[i], b[i + 1]]);
    let le16 = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let be32 = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let le32 = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let le24 = |i: usize| u32::from(b[i]) | (u32::from(b[i + 1]) << 8) | (u32::from(b[i + 2]) << 16);
    if b.starts_with(b"\x89PNG\r\n\x1a\n") && b.len() >= 24 {
        return Some((be32(16), be32(20)));
    }
    if (b.starts_with(b"GIF87a") || b.starts_with(b"GIF89a")) && b.len() >= 10 {
        return Some((u32::from(le16(6)), u32::from(le16(8))));
    }
    if b.starts_with(b"RIFF") && b.len() >= 30 && &b[8..12] == b"WEBP" {
        let chunk = &b[12..16];
        if chunk == b"VP8X" {
            return Some((1 + le24(24), 1 + le24(27)));
        }
        if chunk == b"VP8L" {
            let bits = le32(21);
            return Some(((bits & 0x3fff) + 1, ((bits >> 14) & 0x3fff) + 1));
        }
        if chunk == b"VP8 " {
            return Some((u32::from(le16(26)) & 0x3fff, u32::from(le16(28)) & 0x3fff));
        }
        return None;
    }
    if b.starts_with(b"\xff\xd8") {
        let mut i = 2;
        while i + 9 <= b.len() {
            if b[i] != 0xff {
                return None;
            }
            let m = b[i + 1];
            if m == 0xff {
                i += 1;
            } else if (0xc0..=0xcf).contains(&m) && !matches!(m, 0xc4 | 0xc8 | 0xcc) {
                let h = be16(i + 5);
                let w = be16(i + 7);
                return Some((u32::from(w), u32::from(h)));
            } else if matches!(m, 0xd8 | 0x01) || (0xd0..=0xd7).contains(&m) {
                i += 2;
            } else {
                i += 2 + usize::from(be16(i + 2));
            }
        }
    }
    None
}

fn nazwa_posix(sciezka: &str) -> String {
    let mut ostatni = "";
    for czesc in sciezka.split('/') {
        if czesc.is_empty() || czesc == "." {
            continue;
        }
        ostatni = czesc;
    }
    ostatni.to_owned()
}

fn rozszerzenie_po_kropce(plik: &str) -> &str {
    match plik.rsplit_once('.') {
        Some((przed, _)) => przed,
        None => plik,
    }
}

fn mimetype_obrazu(nazwa: &str) -> &'static str {
    let mala = nazwa.to_lowercase();
    let Some((_, ext)) = mala.rsplit_once('.') else {
        return "";
    };
    match ext {
        "svg" | "svgz" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" | "jpe" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "ico" => "image/vnd.microsoft.icon",
        _ => "",
    }
}

fn token_hex_4() -> Result<String, BladSeo> {
    let mut losowe = [0u8; 4];
    getrandom::getrandom(&mut losowe).map_err(|e| BladSeo::Rdzen(Blad::komunikat(Rodzaj::System, e.to_string())))?;
    Ok(hex(&losowe))
}

fn repr_lista<'a>(elementy: impl IntoIterator<Item = &'a str>) -> String {
    let czesci: Vec<String> = elementy.into_iter().map(system::repr_napisu).collect();
    format!("[{}]", czesci.join(", "))
}

fn skroc_znaki(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

pub fn jest_mapa(dane: &[u8]) -> bool {
    for wzor in [b"<urlset".as_slice(), b"<sitemapindex".as_slice()] {
        let mut od = 0;
        while let Some(off) = dane[od..].windows(wzor.len()).position(|w| w == wzor) {
            let po = od + off + wzor.len();
            if po >= dane.len() || !(dane[po].is_ascii_alphanumeric() || dane[po] == b'_') {
                return true;
            }
            od = od + off + 1;
        }
    }
    false
}

pub fn odpowiedz_tekst(tresc: &[u8], typ: &str) -> String {
    static RE_CHARSET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)charset=([\w-]+)").unwrap());
    let nazwa = RE_CHARSET
        .captures(typ)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_lowercase());
    let Some(nazwa) = nazwa else {
        return String::from_utf8_lossy(tresc).into_owned();
    };
    let normalna = nazwa.replace('_', "-");
    match normalna.as_str() {
        "utf-8" | "utf8" | "u8" | "utf" | "unicode-1-1-utf-8" => String::from_utf8_lossy(tresc).into_owned(),
        "ascii" | "us-ascii" | "646" | "ansi-x3.4-1968" => tresc
            .iter()
            .map(|&b| if b < 0x80 { b as char } else { '\u{fffd}' })
            .collect(),
        "latin-1" | "latin1" | "iso-8859-1" | "iso8859-1" | "l1" | "cp819" => {
            tresc.iter().map(|&b| b as char).collect()
        }
        "windows-1252" | "cp1252" | "1252" => dekoduj_tabele(tresc, &CP1252),
        "iso-8859-2" | "iso8859-2" | "latin2" | "l2" => dekoduj_tabele(tresc, &ISO_8859_2),
        "windows-1250" | "cp1250" | "1250" => dekoduj_tabele(tresc, &CP1250),
        _ => String::from_utf8_lossy(tresc).into_owned(),
    }
}

const CP1252: [u16; 128] = [
    0x20AC, 0xFFFD, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039, 0x0152, 0xFFFD,
    0x017D, 0xFFFD, 0xFFFD, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC, 0x2122, 0x0161, 0x203A,
    0x0153, 0xFFFD, 0x017E, 0x0178, 0x00A0, 0x00A1, 0x00A2, 0x00A3, 0x00A4, 0x00A5, 0x00A6, 0x00A7, 0x00A8, 0x00A9,
    0x00AA, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x00AF, 0x00B0, 0x00B1, 0x00B2, 0x00B3, 0x00B4, 0x00B5, 0x00B6, 0x00B7,
    0x00B8, 0x00B9, 0x00BA, 0x00BB, 0x00BC, 0x00BD, 0x00BE, 0x00BF, 0x00C0, 0x00C1, 0x00C2, 0x00C3, 0x00C4, 0x00C5,
    0x00C6, 0x00C7, 0x00C8, 0x00C9, 0x00CA, 0x00CB, 0x00CC, 0x00CD, 0x00CE, 0x00CF, 0x00D0, 0x00D1, 0x00D2, 0x00D3,
    0x00D4, 0x00D5, 0x00D6, 0x00D7, 0x00D8, 0x00D9, 0x00DA, 0x00DB, 0x00DC, 0x00DD, 0x00DE, 0x00DF, 0x00E0, 0x00E1,
    0x00E2, 0x00E3, 0x00E4, 0x00E5, 0x00E6, 0x00E7, 0x00E8, 0x00E9, 0x00EA, 0x00EB, 0x00EC, 0x00ED, 0x00EE, 0x00EF,
    0x00F0, 0x00F1, 0x00F2, 0x00F3, 0x00F4, 0x00F5, 0x00F6, 0x00F7, 0x00F8, 0x00F9, 0x00FA, 0x00FB, 0x00FC, 0x00FD,
    0x00FE, 0x00FF,
];

pub(crate) const ISO_8859_2: [u16; 128] = [
    0x0080, 0x0081, 0x0082, 0x0083, 0x0084, 0x0085, 0x0086, 0x0087, 0x0088, 0x0089, 0x008A, 0x008B, 0x008C, 0x008D,
    0x008E, 0x008F, 0x0090, 0x0091, 0x0092, 0x0093, 0x0094, 0x0095, 0x0096, 0x0097, 0x0098, 0x0099, 0x009A, 0x009B,
    0x009C, 0x009D, 0x009E, 0x009F, 0x00A0, 0x0104, 0x02D8, 0x0141, 0x00A4, 0x013D, 0x015A, 0x00A7, 0x00A8, 0x0160,
    0x015E, 0x0164, 0x0179, 0x00AD, 0x017D, 0x017B, 0x00B0, 0x0105, 0x02DB, 0x0142, 0x00B4, 0x013E, 0x015B, 0x02C7,
    0x00B8, 0x0161, 0x015F, 0x0165, 0x017A, 0x02DD, 0x017E, 0x017C, 0x0154, 0x00C1, 0x00C2, 0x0102, 0x00C4, 0x0139,
    0x0106, 0x00C7, 0x010C, 0x00C9, 0x0118, 0x00CB, 0x011A, 0x00CD, 0x00CE, 0x010E, 0x0110, 0x0143, 0x0147, 0x00D3,
    0x00D4, 0x0150, 0x00D6, 0x00D7, 0x0158, 0x016E, 0x00DA, 0x0170, 0x00DC, 0x00DD, 0x0162, 0x00DF, 0x0155, 0x00E1,
    0x00E2, 0x0103, 0x00E4, 0x013A, 0x0107, 0x00E7, 0x010D, 0x00E9, 0x0119, 0x00EB, 0x011B, 0x00ED, 0x00EE, 0x010F,
    0x0111, 0x0144, 0x0148, 0x00F3, 0x00F4, 0x0151, 0x00F6, 0x00F7, 0x0159, 0x016F, 0x00FA, 0x0171, 0x00FC, 0x00FD,
    0x0163, 0x02D9,
];

const CP1250: [u16; 128] = [
    0x20AC, 0xFFFD, 0x201A, 0xFFFD, 0x201E, 0x2026, 0x2020, 0x2021, 0xFFFD, 0x2030, 0x0160, 0x2039, 0x015A, 0x0164,
    0x017D, 0x0179, 0xFFFD, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0xFFFD, 0x2122, 0x0161, 0x203A,
    0x015B, 0x0165, 0x017E, 0x017A, 0x00A0, 0x02C7, 0x02D8, 0x0141, 0x00A4, 0x0104, 0x00A6, 0x00A7, 0x00A8, 0x00A9,
    0x015E, 0x00AB, 0x00AC, 0x00AD, 0x00AE, 0x017B, 0x00B0, 0x00B1, 0x02DB, 0x0142, 0x00B4, 0x00B5, 0x00B6, 0x00B7,
    0x00B8, 0x0105, 0x015F, 0x00BB, 0x013D, 0x02DD, 0x013E, 0x017C, 0x0154, 0x00C1, 0x00C2, 0x0102, 0x00C4, 0x0139,
    0x0106, 0x00C7, 0x010C, 0x00C9, 0x0118, 0x00CB, 0x011A, 0x00CD, 0x00CE, 0x010E, 0x0110, 0x0143, 0x0147, 0x00D3,
    0x00D4, 0x0150, 0x00D6, 0x00D7, 0x0158, 0x016E, 0x00DA, 0x0170, 0x00DC, 0x00DD, 0x0162, 0x00DF, 0x0155, 0x00E1,
    0x00E2, 0x0103, 0x00E4, 0x013A, 0x0107, 0x00E7, 0x010D, 0x00E9, 0x0119, 0x00EB, 0x011B, 0x00ED, 0x00EE, 0x010F,
    0x0111, 0x0144, 0x0148, 0x00F3, 0x00F4, 0x0151, 0x00F6, 0x00F7, 0x0159, 0x016F, 0x00FA, 0x0171, 0x00FC, 0x00FD,
    0x0163, 0x02D9,
];

fn dekoduj_tabele(tresc: &[u8], tabela: &[u16; 128]) -> String {
    tresc
        .iter()
        .map(|&b| {
            if b < 0x80 {
                b as char
            } else {
                char::from_u32(u32::from(tabela[usize::from(b - 0x80)])).unwrap_or('\u{fffd}')
            }
        })
        .collect()
}

pub fn ocen_obraz_og_komunikaty(dane: &[u8], typ: &str, gdzie: &str) -> Vec<(Poziom, String)> {
    let mut wynik = Vec::new();
    if typ.to_lowercase().contains("svg") {
        wynik.push((
            Poziom::Warnings,
            format!("obraz OG {gdzie} to SVG: Facebook, X i LinkedIn go nie pokażą (PNG albo JPEG 1200×630)"),
        ));
        return wynik;
    }
    match wymiary_obrazu(dane) {
        None => wynik.push((
            Poziom::Info,
            format!("nie odczytano wymiarów obrazu OG {gdzie} (zalecane 1200×630)"),
        )),
        Some((w, h)) if (w, h) != OG_ROZMIAR => wynik.push((
            Poziom::Warnings,
            format!("obraz OG {gdzie} ma {w}×{h} (zalecane 1200×630)"),
        )),
        Some(_) => wynik.push((Poziom::Info, format!("obraz OG {gdzie}: 1200×630"))),
    }
    wynik
}

fn robots_blokuje(tekst: &str) -> bool {
    let mut w_bloku = false;
    for linia in tekst.split('\n') {
        let linia = linia.strip_suffix('\r').unwrap_or(linia);
        let mala = linia.to_lowercase();
        if mala.starts_with("user-agent:") {
            let reszta = linia.get("user-agent:".len()..).unwrap_or("");
            w_bloku = system::py_strip(reszta) == "*";
            continue;
        }
        if mala.starts_with("user-agent") {
            w_bloku = false;
            continue;
        }
        if w_bloku {
            let przycieta = system::py_strip(linia);
            let mala_przycieta = przycieta.to_lowercase();
            if mala_przycieta.starts_with("disallow:") {
                let reszta = system::py_strip(przycieta.get("disallow:".len()..).unwrap_or(""));
                if reszta == "/" {
                    return true;
                }
            }
        }
    }
    false
}

pub fn ocen_robots_komunikaty(tekst: &str) -> Vec<(Poziom, String)> {
    static RE_HTML: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<(!doctype|html)\b").unwrap());
    let poczatek = skroc_znaki(tekst, 1000);
    if RE_HTML.is_match(&poczatek) {
        vec![(
            Poziom::Errors,
            "robots.txt zwraca HTML (serwer odsyła stronę zamiast pliku)".to_owned(),
        )]
    } else if robots_blokuje(tekst) {
        vec![(
            Poziom::Errors,
            "robots.txt blokuje całą stronę (User-agent: * / Disallow: /)".to_owned(),
        )]
    } else if !tekst.to_lowercase().contains("sitemap:") {
        vec![(Poziom::Warnings, "robots.txt bez wpisu Sitemap:".to_owned())]
    } else {
        Vec::new()
    }
}

pub fn ocen_llms_komunikaty(tekst: &str) -> Vec<(Poziom, String)> {
    if tekst.trim_start_matches(system::py_isspace).starts_with('#') {
        Vec::new()
    } else {
        vec![(
            Poziom::Errors,
            "llms.txt nie zaczyna się od nagłówka „# Nazwa” (szablon: audyt-strony/references/widocznosc.md)"
                .to_owned(),
        )]
    }
}

pub fn meta_content_wartosc(meta: &Value, key: &str, attr: &str) -> Result<Option<Value>, Blad> {
    let Some(lista) = meta.as_array() else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(meta)),
        ));
    };
    for element in lista {
        let Some(mapa) = element.as_object() else {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(element)),
            ));
        };
        let wartosc = mapa.get(attr).and_then(Value::as_str).unwrap_or("");
        if wartosc.to_lowercase() == key.to_lowercase() {
            return Ok(mapa.get("content").cloned());
        }
    }
    Ok(None)
}

pub fn has_link_indeks(linki: &Value, rel: &str) -> Result<Option<usize>, Blad> {
    let Some(lista) = linki.as_array() else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(linki)),
        ));
    };
    for (indeks, element) in lista.iter().enumerate() {
        let Some(mapa) = element.as_object() else {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(element)),
            ));
        };
        let rels = mapa.get("rel").and_then(Value::as_str).unwrap_or("").to_lowercase();
        if system::py_split(&rels).any(|czesc| czesc == rel) {
            return Ok(Some(indeks));
        }
    }
    Ok(None)
}

pub fn canonical_of_linki(linki: &Value) -> Result<String, Blad> {
    let indeks = has_link_indeks(linki, "canonical")?;
    let Some(indeks) = indeks else {
        return Ok(String::new());
    };
    let Some(lista) = linki.as_array() else {
        return Ok(String::new());
    };
    let href = lista
        .get(indeks)
        .and_then(Value::as_object)
        .and_then(|m| m.get("href"))
        .and_then(Value::as_str)
        .unwrap_or("");
    Ok(system::py_strip(href).to_owned())
}

pub fn podsumuj_wartosci(r: &Value) -> Result<Value, Blad> {
    let Some(mapa) = r.as_object() else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(r)),
        ));
    };
    let mut errors = 0usize;
    let mut warnings = 0usize;
    for nazwa in SEKCJE {
        let sekcja = mapa
            .get(nazwa)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, nazwa))?;
        let Some(sekcja_mapa) = sekcja.as_object() else {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not subscriptable", typ_pythona(sekcja)),
            ));
        };
        for (klucz, licznik) in [("errors", &mut errors), ("warnings", &mut warnings)] {
            let lista = sekcja_mapa
                .get(klucz)
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz))?;
            let Some(lista) = lista.as_array() else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("object of type '{}' has no len()", typ_pythona(lista)),
                ));
            };
            *licznik += lista.len();
        }
    }
    let mut wynik = Map::new();
    wynik.insert("errors".to_owned(), Value::from(errors));
    wynik.insert("warnings".to_owned(), Value::from(warnings));
    Ok(Value::Object(wynik))
}

/// Odpowiedź HTTP: status 0 = brak odpowiedzi (DNS, odmowa połączenia, timeout).
#[derive(Debug, Clone, Default)]
pub struct Odpowiedz {
    pub status: i64,
    pub typ: String,
    pub tresc: Vec<u8>,
    pub url: String,
}

impl Odpowiedz {
    pub fn tekst(&self) -> String {
        odpowiedz_tekst(&self.tresc, &self.typ)
    }
}

fn czytaj_do_limitu(mut reader: impl Read, limit: i64) -> io::Result<Vec<u8>> {
    let mut dane = Vec::new();
    if limit < 0 {
        reader.read_to_end(&mut dane)?;
    } else {
        let mut ograniczony = reader.take(limit as u64);
        ograniczony.read_to_end(&mut dane)?;
    }
    Ok(dane)
}

#[derive(Debug, Default)]
struct ProxyOtoczenia {
    http: Option<String>,
    https: Option<String>,
    no: Option<String>,
}

fn ustaw_proxy(mapa: &mut ProxyOtoczenia, klucz: &str, wartosc: &str) {
    match klucz {
        "http" => mapa.http = Some(wartosc.to_owned()),
        "https" => mapa.https = Some(wartosc.to_owned()),
        "no" => mapa.no = Some(wartosc.to_owned()),
        _ => {}
    }
}

fn usun_proxy(mapa: &mut ProxyOtoczenia, klucz: &str) {
    match klucz {
        "http" => mapa.http = None,
        "https" => mapa.https = None,
        "no" => mapa.no = None,
        _ => {}
    }
}

/// Zmienne `<scheme>_proxy` jak `urllib.request.getproxies_environment`: najpierw wszystkie niepuste,
/// w CGI (REQUEST_METHOD) bez HTTP_PROXY, potem małe litery nadpisują albo usuwają.
fn proxy_z_listy(zmienne: impl Iterator<Item = (String, String)>, cgi: bool) -> ProxyOtoczenia {
    let mut wpisy: Vec<(String, String, String)> = Vec::new();
    for (nazwa, wartosc) in zmienne {
        if nazwa.len() > 5
            && nazwa.as_bytes()[nazwa.len() - 6] == b'_'
            && nazwa[nazwa.len() - 5..].eq_ignore_ascii_case("proxy")
        {
            let klucz = nazwa[..nazwa.len() - 6].to_ascii_lowercase();
            wpisy.push((nazwa, wartosc, klucz));
        }
    }
    let mut mapa = ProxyOtoczenia::default();
    for (_, wartosc, klucz) in &wpisy {
        if !wartosc.is_empty() {
            ustaw_proxy(&mut mapa, klucz, wartosc);
        }
    }
    if cgi {
        mapa.http = None;
    }
    for (nazwa, wartosc, klucz) in &wpisy {
        if nazwa.ends_with("_proxy") {
            if wartosc.is_empty() {
                usun_proxy(&mut mapa, klucz);
            } else {
                ustaw_proxy(&mut mapa, klucz, wartosc);
            }
        }
    }
    mapa
}

fn proxy_z_otoczenia() -> ProxyOtoczenia {
    let zmienne = std::env::vars_os().filter_map(|(nazwa, wartosc)| {
        let nazwa = nazwa.into_string().ok()?;
        let wartosc = wartosc.into_string().ok()?;
        Some((nazwa, wartosc))
    });
    proxy_z_listy(zmienne, std::env::var_os("REQUEST_METHOD").is_some())
}

fn host_z_adresu(url: &str) -> Option<String> {
    let netloc = urlsplit(url).netloc;
    let host = netloc.rsplit_once('@').map_or(netloc.as_str(), |(_, h)| h);
    if host.is_empty() { None } else { Some(host.to_owned()) }
}

/// `host:port` jak `urllib.request._splitport`: port tylko z cyfr, inaczej całość to host.
fn podziel_host_port(host: &str) -> (&str, Option<&str>) {
    if let Some((przed, po)) = host.rsplit_once(':')
        && !po.is_empty()
        && po.bytes().all(|b| b.is_ascii_digit())
    {
        return (przed, Some(po));
    }
    (host, None)
}

fn proxy_bypass(host: &str, no_proxy: Option<&str>) -> bool {
    let Some(no_proxy) = no_proxy else {
        return false;
    };
    if no_proxy == "*" {
        return true;
    }
    let host = host.to_lowercase();
    let (hostonly, _) = podziel_host_port(&host);
    for nazwa in no_proxy.split(',') {
        let nazwa = system::py_strip(nazwa);
        if nazwa.is_empty() {
            continue;
        }
        let nazwa = nazwa.trim_start_matches('.').to_lowercase();
        if hostonly == nazwa || host == nazwa {
            return true;
        }
        let z_kropka = format!(".{nazwa}");
        if hostonly.ends_with(&z_kropka) || host.ends_with(&z_kropka) {
            return true;
        }
    }
    false
}

fn proxy_dla_adresu(url: &str, ustawienia: &ProxyOtoczenia) -> Option<String> {
    let host = host_z_adresu(url)?;
    if proxy_bypass(&host, ustawienia.no.as_deref()) {
        return None;
    }
    let sp = urlsplit(url);
    let proxy = match sp.scheme.as_str() {
        "http" => ustawienia.http.as_deref(),
        "https" => ustawienia.https.as_deref(),
        _ => None,
    }?;
    let wartosc = system::py_strip(proxy);
    if wartosc.is_empty() {
        return None;
    }
    if wartosc.contains("://") {
        Some(wartosc.to_owned())
    } else {
        Some(format!("{}://{wartosc}", sp.scheme))
    }
}

/// Dostawca *ring*: ureq i tak używa *ring*, a `aws-lc-rs` wymagałby budowy C; rustls 0.23.49 oznacza
/// `ring::default_provider` jako przestarzały z powodu braku algorytmów post-quantum.
#[allow(deprecated)]
fn dostawca_ring() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

static TLS_KLIENTA: LazyLock<Result<Arc<rustls::ClientConfig>, String>> = LazyLock::new(|| {
    let mut korzenie = rustls::RootCertStore::empty();
    let wynik = rustls_native_certs::load_native_certs();
    let _ = korzenie.add_parsable_certificates(wynik.certs);
    korzenie.roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let budowniczy = rustls::ClientConfig::builder_with_provider(dostawca_ring().into())
        .with_protocol_versions(&[&rustls::version::TLS12, &rustls::version::TLS13])
        .map_err(|e| format!("nie udało się ustawić TLS: {e}"))?;
    Ok(Arc::new(
        budowniczy.with_root_certificates(korzenie).with_no_client_auth(),
    ))
});

/// Certyfikaty z magazynu systemu (firmowe pośredniki) i wbudowana lista jako uzupełnienie.
fn konfiguracja_tls() -> Result<Arc<rustls::ClientConfig>, String> {
    TLS_KLIENTA.clone()
}

fn agent_http(proxy: Option<&str>, tls: Arc<rustls::ClientConfig>) -> Result<ureq::Agent, String> {
    let mut budowniczy = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(30))
        .timeout_read(Duration::from_secs(30))
        .timeout_write(Duration::from_secs(30))
        .redirects(0)
        .tls_config(tls);
    if let Some(proxy) = proxy {
        budowniczy = budowniczy.proxy(ureq::Proxy::new(proxy).map_err(|e| e.to_string())?);
    }
    Ok(budowniczy.build())
}

/// Schemat adresu jak `urllib.request.Request`: `ValueError`, gdy brak `schemat:`.
fn schemat_z_url(url: &str) -> Result<String, BladSeo> {
    let kandydat = match url.find(':') {
        Some(koniec) if koniec > 0 && !url[..koniec].contains('/') => &url[..koniec],
        _ => {
            return Err(BladSeo::Rdzen(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("unknown url type: {}", system::repr_napisu(url)),
            )));
        }
    };
    Ok(kandydat.to_ascii_lowercase())
}

fn prefiks_errno() -> &'static str {
    if cfg!(windows) { "WinError" } else { "Errno" }
}

fn errno_z_tekstu(tekst: &str) -> Option<i32> {
    let start = tekst.find("os error ")?;
    let reszta = &tekst[start + "os error ".len()..];
    let koniec = reszta.find(|c: char| !c.is_ascii_digit()).unwrap_or(reszta.len());
    reszta[..koniec].parse().ok()
}

fn komunikat_z_tekstu_bledu(tekst: &str) -> String {
    if let Some(kod) = errno_z_tekstu(tekst) {
        return format!(
            "<urlopen error [{} {kod}] {}>",
            prefiks_errno(),
            system::opis_bledu(kod)
        );
    }
    let mala = tekst.to_lowercase();
    if mala.contains("name or service not known") || mala.contains("no address associated") {
        let (kod, opis) = if cfg!(windows) {
            (11001, "getaddrinfo failed")
        } else if mala.contains("no address associated") {
            (-5, "No address associated with hostname")
        } else {
            (-2, "Name or service not known")
        };
        return format!("<urlopen error [{} {kod}] {opis}>", prefiks_errno());
    }
    if mala.contains("temporary failure in name resolution") {
        let (kod, opis) = if cfg!(windows) {
            (11002, "getaddrinfo failed")
        } else {
            (-3, "Temporary failure in name resolution")
        };
        return format!("<urlopen error [{} {kod}] {opis}>", prefiks_errno());
    }
    #[cfg(unix)]
    {
        if mala.contains("connection refused") {
            let kod = libc::ECONNREFUSED;
            return format!(
                "<urlopen error [{} {kod}] {}>",
                prefiks_errno(),
                system::opis_bledu(kod)
            );
        }
    }
    if mala.contains("timed out") || mala.contains("timeout") {
        return "<urlopen error timed out>".to_owned();
    }
    format!("<urlopen error {tekst}>")
}

fn komunikat_bledu_ureq(e: &ureq::Error) -> String {
    komunikat_z_tekstu_bledu(&e.to_string())
}

fn komunikat_io(e: &io::Error) -> String {
    if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) {
        return "timed out".to_owned();
    }
    if let Some(kod) = e.raw_os_error() {
        return format!("[{} {kod}] {}", prefiks_errno(), system::opis_bledu(kod));
    }
    e.to_string()
}

fn odpowiedz_bledu(url: &str, tekst: &str) -> Odpowiedz {
    Odpowiedz {
        status: 0,
        typ: String::new(),
        tresc: tekst.as_bytes().to_vec(),
        url: url.to_owned(),
    }
}

fn pobierz_bez_przerwania(url: &str, limit: i64) -> Result<Odpowiedz, BladSeo> {
    let schemat = schemat_z_url(url)?;
    if !matches!(schemat.as_str(), "http" | "https") {
        return Ok(odpowiedz_bledu(
            url,
            &format!("<urlopen error unknown url type: {schemat}>"),
        ));
    }
    let sp = urlsplit(url);
    if sp.netloc.is_empty() {
        return Ok(odpowiedz_bledu(url, "<urlopen error no host given>"));
    }
    let tls = match konfiguracja_tls() {
        Ok(tls) => tls,
        Err(e) => return Ok(odpowiedz_bledu(url, &format!("<urlopen error {e}>"))),
    };
    let proxy = proxy_z_otoczenia();
    let mut obecny = url.to_owned();
    let mut przekierowan = 0usize;
    loop {
        let ustawienia = proxy_dla_adresu(&obecny, &proxy);
        let agent = match agent_http(ustawienia.as_deref(), tls.clone()) {
            Ok(agent) => agent,
            Err(e) => return Ok(odpowiedz_bledu(url, &format!("<urlopen error {e}>"))),
        };
        let wynik = agent.get(&obecny).set("User-Agent", UA).call();
        let (kod, resp) = match wynik {
            Ok(resp) => (i64::from(resp.status()), resp),
            Err(ureq::Error::Status(kod, resp)) => (i64::from(kod), resp),
            Err(e) => return Ok(odpowiedz_bledu(url, &komunikat_bledu_ureq(&e))),
        };
        if matches!(kod, 301 | 302 | 303 | 307 | 308)
            && let Some(lokacja) = resp.header("Location")
            && przekierowan < 10
            && let Ok(nowy) = Url::parse(&obecny).and_then(|b| b.join(lokacja))
        {
            obecny = nowy.to_string();
            przekierowan += 1;
            continue;
        }
        let typ = resp.header("Content-Type").unwrap_or("").to_owned();
        let tresc = match czytaj_do_limitu(resp.into_reader(), limit) {
            Ok(tresc) => tresc,
            Err(e) => return Ok(odpowiedz_bledu(url, &komunikat_io(&e))),
        };
        let url_wyniku = if (200..300).contains(&kod) {
            obecny
        } else {
            url.to_owned()
        };
        return Ok(Odpowiedz {
            status: kod,
            typ,
            tresc,
            url: url_wyniku,
        });
    }
}

pub fn pobierz_z_przerwaniem(
    url: &str,
    limit: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Odpowiedz, BladSeo> {
    let adres = url.to_owned();
    let (nadawca, odbiorca) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = nadawca.send(pobierz_bez_przerwania(&adres, limit));
    });
    loop {
        przerwanie().map_err(BladSeo::Przerwanie)?;
        match odbiorca.recv_timeout(jarvo_fundament::KROK_PRZERWANIA) {
            Ok(wynik) => return wynik,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                return Ok(Odpowiedz {
                    status: 0,
                    typ: String::new(),
                    tresc: "połączenie przerwane".as_bytes().to_vec(),
                    url: url.to_owned(),
                });
            }
        }
    }
}

/// Pobieranie adresu w ocenie strony (natywne albo przez wywołanie zwrotne Pythona).
pub trait Pobieranie {
    fn pobierz(
        &mut self,
        url: &str,
        limit: Option<i64>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Odpowiedz, BladSeo>;
}

/// Natywne pobieranie przez HTTPS/HTTP z limitem bajtów i przerwaniem.
#[derive(Debug, Clone, Copy, Default)]
pub struct PobieranieNatywne;

impl Pobieranie for PobieranieNatywne {
    fn pobierz(
        &mut self,
        url: &str,
        limit: Option<i64>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Odpowiedz, BladSeo> {
        pobierz_z_przerwaniem(url, limit.unwrap_or(5_000_000), przerwanie)
    }
}

static RE_HTML_STRONA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<(html|head|body)\b").unwrap());
static RE_SITEMAP_LINIA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?im)^\s*sitemap:\s*(\S+)").unwrap());
static RE_LOC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<loc>\s*([^<\s]+)\s*</loc>").unwrap());
static RE_BRUDNY_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Z_ ]|%20|\.(php|aspx?)$|/\d{4,}(/|$)").unwrap());
static RE_BRUDNY_QUERY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|&)(id|p|page_id|cat)=\d").unwrap());
static RE_404_HTML: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<html\b").unwrap());
static RE_404_TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<title\b[^>]*>\s*\S").unwrap());

fn blad_json_python(tekst: &str, e: &serde_json::Error) -> String {
    let pelny = e.to_string();
    let komunikat = pelny
        .strip_suffix(&format!(" at line {} column {}", e.line(), e.column()))
        .unwrap_or(&pelny);
    let mapa = match komunikat {
        "key must be a string" => "Expecting property name enclosed in double quotes",
        "expected value" => "Expecting value",
        "trailing characters" => "Extra data",
        "EOF while parsing a value" => "Expecting value",
        "EOF while parsing a string" => "Unterminated string starting at",
        "EOF while parsing an object" => "Expecting property name enclosed in double quotes",
        "EOF while parsing a list" => "Expecting ',' delimiter",
        "expected `:`" => "Expecting ':' delimiter",
        "expected `,` or `}`" => "Expecting ',' delimiter",
        "expected `,` or `]`" => "Expecting ',' delimiter",
        "invalid escape" => "Invalid \\escape",
        "control character (\\u0000-\\u001F) found" => "Invalid control character at",
        "number out of range" => "Expecting value",
        "expected ident" => "Expecting value",
        _ => komunikat,
    };
    let linia = e.line();
    let kolumna = e.column();
    let wiersze: Vec<&str> = tekst.split_inclusive('\n').collect();
    let poczatek: usize = wiersze.iter().take(linia.saturating_sub(1)).map(|s| s.len()).sum();
    let mut koniec = (poczatek + kolumna.saturating_sub(1)).min(tekst.len());
    while koniec > poczatek && !tekst.is_char_boundary(koniec) {
        koniec -= 1;
    }
    let kolumna_znakow = tekst[poczatek..koniec].chars().count() + 1;
    let pozycja = tekst[..koniec].chars().count();
    format!("{mapa}: line {linia} column {kolumna_znakow} (char {pozycja})")
}

fn attr_tekst<'a>(m: &'a Map<String, Value>, klucz: &str) -> Option<&'a str> {
    m.get(klucz).and_then(Value::as_str)
}

fn img_src(m: &Map<String, Value>) -> String {
    attr_tekst(m, "src")
        .map(str::to_owned)
        .unwrap_or_else(|| "?".to_owned())
}

fn dodaj_typy_jsonld(wartosc: &Value, typy: &mut Vec<String>) {
    match wartosc {
        Value::Array(lista) => {
            for element in lista {
                if let Some(tekst) = element.as_str() {
                    if !tekst.is_empty() {
                        typy.push(tekst.to_owned());
                    }
                } else if prawdziwa(element) {
                    typy.push(tekst_pythona(element));
                }
            }
        }
        Value::String(tekst) if !tekst.is_empty() => typy.push(tekst.clone()),
        inne if prawdziwa(inne) => typy.push(tekst_pythona(inne)),
        _ => {}
    }
}

fn analizuj_wewnatrz(
    html: &str,
    url: Option<&str>,
    podglad: bool,
    strona_404: bool,
    pobieranie: &mut dyn Pobieranie,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Sekcje, StronaParsera), BladSeo> {
    przerwanie().map_err(BladSeo::Przerwanie)?;
    let mut strona_parsera = StronaParsera::nowy();
    strona_parsera.wczytaj(html, false);
    let p = &strona_parsera.strona;
    let mut r = Sekcje::default();
    let siec = url.is_some_and(|u| !u.is_empty() && u.starts_with("http"));
    let (host, origin) = if siec {
        let u = url.unwrap_or("");
        let sp = urlsplit(u);
        (sp.netloc.to_lowercase(), format!("{}://{}", sp.scheme, sp.netloc))
    } else {
        (String::new(), String::new())
    };

    let title = system::py_split(&p.title).collect::<Vec<_>>().join(" ");
    let dlugosc = title.chars().count();
    if title.is_empty() {
        r.head.dodaj(Poziom::Errors, "brak <title>");
    } else if !(15..=60).contains(&dlugosc) {
        r.head.dodaj(
            Poziom::Warnings,
            format!(
                "title ma {dlugosc} znaków (zalecane 15–60): {}",
                system::repr_napisu(&title)
            ),
        );
    } else {
        r.head.dodaj(
            Poziom::Info,
            format!("title ({dlugosc}): {}", system::repr_napisu(&title)),
        );
    }
    let desc = p.meta_tekst("description", "name");
    match desc.as_deref() {
        None | Some("") => r.head.dodaj(Poziom::Errors, "brak meta description"),
        Some(tekst) => {
            let n = tekst.chars().count();
            if !(70..=160).contains(&n) {
                r.head
                    .dodaj(Poziom::Warnings, format!("description ma {n} znaków (zalecane 70–160)"));
            }
        }
    }
    let canonical = p.canonical_of();
    if canonical.is_empty() {
        if !strona_404 {
            r.head.dodaj(Poziom::Errors, "brak link rel=canonical");
        }
    } else if !bezwzgledny(&canonical) {
        r.head.dodaj(
            Poziom::Errors,
            format!(
                "canonical nie jest bezwzględnym adresem http(s): {}",
                system::repr_napisu(&canonical)
            ),
        );
    } else if !host.is_empty() {
        let sp = urlsplit(&canonical);
        if sp.netloc.to_lowercase() != host {
            if podglad {
                r.head.dodaj(
                    Poziom::Info,
                    format!(
                        "canonical na {} (podgląd na {host}: dobrze, jeśli to domena produkcyjna)",
                        sp.netloc
                    ),
                );
            } else {
                r.head.dodaj(
                    Poziom::Errors,
                    format!("canonical wskazuje inny host ({}) niż strona ({host})", sp.netloc),
                );
            }
        }
    }
    if p.html_attrs
        .get("lang")
        .and_then(Value::as_str)
        .unwrap_or("")
        .is_empty()
    {
        r.head.dodaj(Poziom::Errors, "brak atrybutu lang w <html>");
    }
    if !p
        .meta_tekst("viewport", "name")
        .as_deref()
        .is_some_and(|s| !s.is_empty())
    {
        r.head.dodaj(Poziom::Errors, "brak meta viewport");
    }
    let robots = p.meta_tekst("robots", "name").unwrap_or_default().to_lowercase();
    if robots.contains("noindex") {
        if strona_404 {
            r.head.dodaj(Poziom::Info, "strona 404 z noindex");
        } else if podglad {
            r.head.dodaj(
                Poziom::Info,
                format!(
                    "meta robots {}: dopuszczalne na podglądzie, nie na produkcji",
                    system::repr_napisu(&robots)
                ),
            );
        } else {
            r.head.dodaj(
                Poziom::Errors,
                format!("meta robots zawiera noindex: {}", system::repr_napisu(&robots)),
            );
        }
    } else if strona_404 {
        r.head.dodaj(
            Poziom::Warnings,
            "strona 404 bez <meta name=\"robots\" content=\"noindex\">",
        );
    }

    if p.has_link("icon").is_none() && p.has_link("shortcut").is_none() {
        r.icons.dodaj(Poziom::Errors, "brak favicon (link rel=icon)");
    }
    if p.has_link("apple-touch-icon").is_none() {
        r.icons.dodaj(Poziom::Warnings, "brak apple-touch-icon");
    }
    if p.has_link("manifest").is_none() {
        r.icons.dodaj(Poziom::Warnings, "brak manifestu (link rel=manifest)");
    }
    if !p
        .meta_tekst("theme-color", "name")
        .as_deref()
        .is_some_and(|s| !s.is_empty())
    {
        r.icons.dodaj(Poziom::Info, "brak meta theme-color");
    }

    for key in ["og:title", "og:description", "og:image", "og:url", "og:type"] {
        let brak = p.meta_tekst(key, "property").as_deref().is_none_or(|s| s.is_empty());
        if brak {
            let poziom = if key == "og:title" || key == "og:image" {
                Poziom::Errors
            } else {
                Poziom::Warnings
            };
            r.og.dodaj(poziom, format!("brak {key}"));
        }
    }
    let twitter = p
        .meta_tekst("twitter:card", "name")
        .filter(|s| !s.is_empty())
        .or_else(|| p.meta_tekst("twitter:card", "property").filter(|s| !s.is_empty()));
    if twitter.is_none() {
        r.og.dodaj(Poziom::Errors, "brak twitter:card (summary_large_image)");
    }
    let og_image = system::py_strip(p.meta_tekst("og:image", "property").as_deref().unwrap_or("")).to_owned();
    if !og_image.is_empty() && !bezwzgledny(&og_image) {
        r.og.dodaj(
            Poziom::Errors,
            format!(
                "og:image nie jest bezwzględnym adresem http(s): {}",
                system::repr_napisu(&og_image)
            ),
        );
    } else if !og_image.is_empty() {
        let w = p.meta_tekst("og:image:width", "property").filter(|s| !s.is_empty());
        let h = p.meta_tekst("og:image:height", "property").filter(|s| !s.is_empty());
        if let (Some(w), Some(h)) = (&w, &h)
            && (system::py_strip(w), system::py_strip(h)) != ("1200", "630")
        {
            r.og.dodaj(
                Poziom::Warnings,
                format!("og:image:width/height = {w}×{h} (zalecane 1200×630)"),
            );
        }
        if siec {
            let sp = urlsplit(&og_image);
            let mut adres = og_image.clone();
            if podglad && sp.netloc.to_lowercase() != host {
                adres = format!(
                    "{origin}{}{}",
                    sp.path,
                    if sp.query.is_empty() {
                        String::new()
                    } else {
                        format!("?{}", sp.query)
                    }
                );
                r.og.dodaj(
                    Poziom::Info,
                    format!("obraz OG z {} sprawdzony na podglądzie: {}", sp.netloc, sp.path),
                );
            }
            let o = pobieranie.pobierz(&adres, Some(2_000_000), przerwanie)?;
            if o.status != 200 {
                r.og.dodaj(Poziom::Errors, format!("obraz OG {adres}: {}", opis(o.status)));
            } else if !o.typ.to_lowercase().starts_with("image/") {
                let typ_repr = if o.typ.is_empty() { "brak" } else { o.typ.as_str() };
                r.og.dodaj(
                    Poziom::Errors,
                    format!(
                        "obraz OG {adres}: Content-Type {} (wymagane image/*)",
                        system::repr_napisu(typ_repr)
                    ),
                );
            } else {
                for (poziom, tekst) in ocen_obraz_og_komunikaty(&o.tresc, &o.typ, &adres) {
                    r.og.dodaj(poziom, tekst);
                }
            }
        }
    }

    let mut typy: Vec<String> = Vec::new();
    for raw in &p.scripts_ld {
        match jarvo_fundament::json::loads(raw) {
            Ok(dane) => {
                let elementy: Vec<&Value> = match &dane {
                    Value::Array(lista) => lista.iter().collect(),
                    Value::Object(mapa) => match mapa.get("@graph") {
                        Some(Value::Array(lista)) => lista.iter().collect(),
                        Some(_) => Vec::new(),
                        None => vec![&dane],
                    },
                    _ => Vec::new(),
                };
                for element in elementy {
                    if let Some(mapa) = element.as_object()
                        && let Some(typ) = mapa.get("@type")
                    {
                        dodaj_typy_jsonld(typ, &mut typy);
                    }
                }
            }
            Err(e) => r.jsonld.dodaj(
                Poziom::Errors,
                format!("niepoprawny JSON-LD: {}", blad_json_python(raw, &e)),
            ),
        }
    }
    if p.scripts_ld.is_empty() {
        r.jsonld.dodaj(Poziom::Warnings, "brak danych strukturalnych JSON-LD");
    } else {
        typy.sort();
        typy.dedup();
        r.jsonld.dodaj(
            Poziom::Info,
            format!("typy: {}", repr_lista(typy.iter().map(String::as_str))),
        );
    }

    let h1 = p.headings.iter().filter(|(tag, _)| tag == "h1").count();
    if h1 != 1 {
        let poziom = if h1 == 0 { Poziom::Errors } else { Poziom::Warnings };
        r.content.dodaj(poziom, format!("liczba H1: {h1} (zalecane 1)"));
    }
    let poziomy: Vec<u32> = p
        .headings
        .iter()
        .filter_map(|(tag, _)| tag.chars().nth(1).and_then(|c| c.to_digit(10)))
        .collect();
    for para in poziomy.windows(2) {
        if para[1] > para[0] + 1 {
            r.content.dodaj(
                Poziom::Warnings,
                format!("przeskok nagłówków h{} → h{}", para[0], para[1]),
            );
            break;
        }
    }
    let main = p.licznik_landmarku("main");
    if main == 0 {
        r.content
            .dodaj(Poziom::Errors, "brak <main> (główna treść strony w jednym <main>)");
    } else if main > 1 {
        r.content
            .dodaj(Poziom::Warnings, format!("{main} elementy <main> (powinien być jeden)"));
    }
    let brak_lm: Vec<String> = ["header", "nav", "footer"]
        .into_iter()
        .filter(|tag| p.licznik_landmarku(tag) == 0)
        .map(|tag| format!("<{tag}>"))
        .collect();
    if !brak_lm.is_empty() {
        r.content
            .dodaj(Poziom::Warnings, format!("brak landmarków: {}", brak_lm.join(", ")));
    }
    let no_alt: Vec<String> = p.imgs.iter().filter(|m| !m.contains_key("alt")).map(img_src).collect();
    let todo: Vec<String> = p
        .imgs
        .iter()
        .filter(|m| system::py_strip(attr_tekst(m, "alt").unwrap_or("")).to_lowercase() == "todo")
        .map(img_src)
        .collect();
    let mut ogolne: Vec<String> = Vec::new();
    for m in &p.imgs {
        let alt = system::py_strip(attr_tekst(m, "alt").unwrap_or("")).to_lowercase();
        if alt.is_empty() || alt == "todo" {
            continue;
        }
        let sp = urlsplit(attr_tekst(m, "src").unwrap_or(""));
        let plik = nazwa_posix(&sp.path).to_lowercase();
        let bez_rozszerzenia = rozszerzenie_po_kropce(&plik);
        if ALT_OGOLNE.contains(&alt.as_str()) || alt == plik || alt == bez_rozszerzenia {
            ogolne.push(img_src(m));
        }
    }
    let no_dims: Vec<String> = p
        .imgs
        .iter()
        .filter(|m| {
            !(attr_tekst(m, "width").is_some_and(|s| !s.is_empty())
                && attr_tekst(m, "height").is_some_and(|s| !s.is_empty()))
        })
        .map(img_src)
        .collect();
    if !no_alt.is_empty() {
        r.content.dodaj(
            Poziom::Errors,
            format!(
                "{} obrazów bez alt, np. {}",
                no_alt.len(),
                repr_lista(no_alt.iter().take(3).map(String::as_str))
            ),
        );
    }
    if !todo.is_empty() {
        r.content.dodaj(
            Poziom::Errors,
            format!(
                "{} obrazów z alt=\"TODO\" (opisz obraz albo alt=\"\" dla ozdobnika), np. {}",
                todo.len(),
                repr_lista(todo.iter().take(3).map(String::as_str))
            ),
        );
    }
    if !ogolne.is_empty() {
        r.content.dodaj(
            Poziom::Warnings,
            format!(
                "{} obrazów z alt bez opisu (nazwa pliku albo „zdjęcie”), np. {}",
                ogolne.len(),
                repr_lista(ogolne.iter().take(3).map(String::as_str))
            ),
        );
    }
    if !no_dims.is_empty() {
        r.content.dodaj(
            Poziom::Warnings,
            format!(
                "{} obrazów bez width/height (CLS), np. {}",
                no_dims.len(),
                repr_lista(no_dims.iter().take(3).map(String::as_str))
            ),
        );
    }

    let mut wewn: Vec<UrlSplit> = Vec::new();
    for href in &p.anchors {
        let sp = urlsplit(href);
        if matches!(sp.scheme.as_str(), "mailto" | "tel" | "javascript") || href.starts_with('#') {
            continue;
        }
        if sp.netloc.is_empty() || sp.netloc == host {
            wewn.push(sp);
        }
    }
    if p.headings.len() > 2 && wewn.len() < 3 {
        r.content.dodaj(
            Poziom::Warnings,
            format!(
                "tylko {} linków wewnętrznych (zalecane ≥ 3 do powiązanych podstron)",
                wewn.len()
            ),
        );
    }
    let mut brudne_zbior = std::collections::HashSet::new();
    for sp in &wewn {
        if RE_BRUDNY_PATH.is_match(&sp.path) || RE_BRUDNY_QUERY.is_match(&sp.query) {
            let mut adres = sp.path.clone();
            if !sp.query.is_empty() {
                adres.push('?');
                adres.push_str(&sp.query);
            }
            brudne_zbior.insert(adres);
        }
    }
    let mut brudne: Vec<String> = brudne_zbior.into_iter().collect();
    brudne.sort();
    if !brudne.is_empty() {
        r.content.dodaj(
            Poziom::Warnings,
            format!(
                "nieczyste adresy ({}), np. {}: małe litery, myślniki, słowa zamiast ID",
                brudne.len(),
                repr_lista(brudne.iter().take(3).map(String::as_str))
            ),
        );
    }

    if siec {
        let komunikaty = crawl_siec_komunikaty(&origin, pobieranie, przerwanie)?;
        for (poziom, tekst) in komunikaty {
            r.crawl.dodaj(poziom, tekst);
        }
    }
    let hreflangi = p.hreflangi();
    if !hreflangi.is_empty() {
        r.crawl.dodaj(
            Poziom::Info,
            format!("hreflang: {}", repr_lista(hreflangi.iter().map(String::as_str))),
        );
    }
    Ok((r, strona_parsera))
}

pub fn crawl_siec_komunikaty(
    origin: &str,
    pobieranie: &mut dyn Pobieranie,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<(Poziom, String)>, BladSeo> {
    let mut c = Wiadomosci::default();
    let o = pobieranie.pobierz(&format!("{origin}/robots.txt"), None, przerwanie)?;
    let robots_txt = if o.status == 200 { o.tekst() } else { String::new() };
    if o.status != 200 {
        c.dodaj(Poziom::Errors, format!("brak robots.txt ({})", opis(o.status)));
    } else {
        for (poziom, tekst) in ocen_robots_komunikaty(&robots_txt) {
            c.dodaj(poziom, tekst);
        }
    }
    let mut sciezki = vec!["/sitemap.xml".to_owned(), "/sitemap-index.xml".to_owned()];
    for cap in RE_SITEMAP_LINIA.captures_iter(&robots_txt) {
        if let Some(m) = cap.get(1) {
            sciezki.push(urlsplit(m.as_str()).path);
        }
    }
    let mut widziane = std::collections::HashSet::new();
    let mut znaleziono = false;
    for s in sciezki.into_iter().filter(|s| !s.is_empty()) {
        if !widziane.insert(s.clone()) {
            continue;
        }
        let o = pobieranie.pobierz(&format!("{origin}{s}"), None, przerwanie)?;
        if o.status == 200 && jest_mapa(&o.tresc) {
            c.dodaj(Poziom::Info, format!("sitemap: {s}"));
            znaleziono = true;
            break;
        }
    }
    if !znaleziono {
        c.dodaj(
            Poziom::Errors,
            "brak sitemap (sitemap.xml, sitemap-index.xml ani adresu z robots.txt z <urlset>/<sitemapindex>)",
        );
    }
    let o = pobieranie.pobierz(&format!("{origin}/llms.txt"), None, przerwanie)?;
    if o.status != 200 {
        c.dodaj(
            Poziom::Errors,
            format!(
                "brak /llms.txt ({}; mapa strony dla wyszukiwarek AI: ChatGPT, Perplexity, Claude)",
                opis(o.status)
            ),
        );
    } else {
        for (poziom, tekst) in ocen_llms_komunikaty(&o.tekst()) {
            c.dodaj(poziom, tekst);
        }
    }
    let sciezka = format!("/jarvo-nie-istnieje-{}", token_hex_4()?);
    let o = pobieranie.pobierz(&format!("{origin}{sciezka}"), None, przerwanie)?;
    if o.status == 200 {
        c.dodaj(
            Poziom::Errors,
            format!("soft 404: nieistniejący adres {sciezka} zwraca HTTP 200 (potrzebna strona 404 ze statusem 404)"),
        );
    } else if o.status != 404 && o.status != 410 {
        c.dodaj(
            Poziom::Errors,
            format!("nieistniejący adres {sciezka} zwraca {} zamiast 404", opis(o.status)),
        );
    } else {
        let tekst = o.tekst();
        if !o.typ.to_lowercase().contains("html") && !RE_404_HTML.is_match(&tekst) {
            c.dodaj(Poziom::Warnings, "strona 404 bez własnej treści (pusta albo nie HTML)");
        } else if !RE_404_TITLE.is_match(&tekst) {
            c.dodaj(Poziom::Warnings, "strona 404 bez <title>");
        } else {
            c.dodaj(Poziom::Info, format!("strona 404: {sciezka} → HTTP {}", o.status));
        }
    }
    let mut wynik = Vec::new();
    for tekst in c.errors {
        wynik.push((Poziom::Errors, tekst));
    }
    for tekst in c.warnings {
        wynik.push((Poziom::Warnings, tekst));
    }
    for tekst in c.info {
        wynik.push((Poziom::Info, tekst));
    }
    Ok(wynik)
}

pub fn analizuj_z_pobieraniem(
    html: &str,
    url: Option<&str>,
    podglad: bool,
    strona_404: bool,
    pobieranie: &mut dyn Pobieranie,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Value, StronaParsera), BladSeo> {
    let (sekcje, strona) = analizuj_wewnatrz(html, url, podglad, strona_404, pobieranie, przerwanie)?;
    Ok((sekcje.do_wartosci(), strona))
}

pub fn check_z_pobieraniem(
    html: &str,
    url: Option<&str>,
    podglad: bool,
    strona_404: bool,
    pobieranie: &mut dyn Pobieranie,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladSeo> {
    analizuj_wewnatrz(html, url, podglad, strona_404, pobieranie, przerwanie).map(|(sekcje, _)| sekcje.do_wartosci())
}

#[derive(Debug, Default)]
struct MapaWartosci(Vec<(String, Vec<String>)>);

impl MapaWartosci {
    fn dodaj(&mut self, wartosc: &str, rel: &str) {
        if let Some((_, pliki)) = self.0.iter_mut().find(|(wart, _)| wart == wartosc) {
            pliki.push(rel.to_owned());
        } else {
            self.0.push((wartosc.to_owned(), vec![rel.to_owned()]));
        }
    }
}

fn czytaj_tekst_zastepczo(p: &Path) -> Result<String, Blad> {
    let dane = przenosne::czytaj(p, 10)?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(nowe_linie(&tekst).into_owned())
}

fn zbierz_html(katalog: &Path) -> Result<Vec<String>, Blad> {
    let mut wynik = Vec::new();
    zbierz_html_w(katalog, "", &mut wynik)?;
    wynik.sort_by(|a, b| a.split('/').cmp(b.split('/')));
    Ok(wynik)
}

fn zbierz_html_w(katalog: &Path, rel: &str, wynik: &mut Vec<String>) -> Result<(), Blad> {
    let wpisy = fs::read_dir(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, katalog))?;
        let nazwa = wpis.file_name();
        let nazwa_tekst = nazwa.to_string_lossy().into_owned();
        let sciezka = wpis.path();
        let typ = wpis.file_type().map_err(|e| Blad::systemu(e, &sciezka))?;
        let nowa_rel = if rel.is_empty() {
            nazwa_tekst.clone()
        } else {
            format!("{rel}/{nazwa_tekst}")
        };
        if nazwa_tekst.ends_with(".html") {
            wynik.push(nowa_rel.clone());
        }
        if typ.is_dir() {
            zbierz_html_w(&sciezka, &nowa_rel, wynik)?;
        }
    }
    Ok(())
}

pub fn check_dir(
    katalog: &Path,
    base_url: Option<&str>,
    podglad: bool,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladSeo> {
    let katalog = system::pathlib(katalog.as_os_str());
    let mut w = Wiadomosci::default();
    let mut strony: Vec<Value> = Vec::new();
    let base = base_url.filter(|s| !s.is_empty());
    let (oczekiwany, prefiks) = match base {
        Some(b) => {
            let sp = urlsplit(b);
            (sp.netloc.to_lowercase(), sp.path.trim_end_matches('/').to_owned())
        }
        None => (String::new(), String::new()),
    };
    let mut wartosci = [
        MapaWartosci::default(),
        MapaWartosci::default(),
        MapaWartosci::default(),
    ];
    let mut trasy: Vec<(String, String)> = Vec::new();
    let pliki = zbierz_html(&katalog)?;
    let mut suma_bledow = 0usize;
    let mut suma_ostrzezen = 0usize;
    let mut puste = PobieranieNatywne;
    for rel in pliki {
        przerwanie().map_err(BladSeo::Przerwanie)?;
        let plik = system::pathlib(katalog.join(&rel).as_os_str());
        let html = czytaj_tekst_zastepczo(&plik)?;
        if !RE_HTML_STRONA.is_match(&html) {
            w.dodaj(
                Poziom::Info,
                format!("{rel}: pominięty (nie strona HTML, np. plik weryfikacji)"),
            );
            continue;
        }
        let jest_404 = rel == "404.html";
        let (mut sekcje, strona_parsera) = analizuj_wewnatrz(&html, None, podglad, jest_404, &mut puste, przerwanie)?;
        let p = &strona_parsera.strona;
        if p.meta_refresh() {
            w.dodaj(Poziom::Info, format!("{rel}: przekierowanie (meta refresh), pominięte"));
            continue;
        }
        let trasa_wart = format!("{prefiks}{}", trasa(&rel));
        let kan = p.canonical_of();
        if bezwzgledny(&kan) {
            let sp = urlsplit(&kan);
            if !oczekiwany.is_empty() && sp.netloc.to_lowercase() != oczekiwany {
                sekcje.head.dodaj(
                    Poziom::Errors,
                    format!("canonical na hoście {}, a --base-url to {oczekiwany}", sp.netloc),
                );
            }
            if !jest_404 && normuj(&sp.path) != normuj(&trasa_wart) {
                sekcje.head.dodaj(
                    Poziom::Warnings,
                    format!(
                        "canonical {} nie wskazuje tej strony ({})",
                        system::repr_napisu(&sp.path),
                        system::repr_napisu(&trasa_wart)
                    ),
                );
            }
        }
        let og = system::py_strip(p.meta_tekst("og:image", "property").as_deref().unwrap_or("")).to_owned();
        if bezwzgledny(&og) {
            let sp = urlsplit(&og);
            let mut sciezka = unquote(&sp.path);
            if !prefiks.is_empty() && sciezka.starts_with(&format!("{prefiks}/")) {
                sciezka = sciezka[prefiks.len()..].to_owned();
            }
            let obraz = system::pathlib(katalog.join(sciezka.trim_start_matches('/')).as_os_str());
            if !obraz.is_file() {
                let nazwa_katalogu = system::nazwa(&katalog).to_string_lossy().into_owned();
                sekcje.og.dodaj(
                    Poziom::Errors,
                    format!("obraz OG {sciezka} nie istnieje w {nazwa_katalogu}/"),
                );
            } else {
                let dane = przenosne::czytaj(&obraz, 10)?;
                let dane = &dane[..dane.len().min(2_000_000)];
                let typ = mimetype_obrazu(&system::nazwa(&obraz).to_string_lossy());
                for (poziom, tekst) in ocen_obraz_og_komunikaty(dane, typ, &sciezka) {
                    sekcje.og.dodaj(poziom, tekst);
                }
            }
        }
        if !jest_404 {
            trasy.push((rel.clone(), trasa_wart.clone()));
            let wart_title = system::py_split(&p.title).collect::<Vec<_>>().join(" ");
            let wart_desc = system::py_split(p.meta_tekst("description", "name").as_deref().unwrap_or(""))
                .collect::<Vec<_>>()
                .join(" ");
            let wart_can = system::py_split(&kan).collect::<Vec<_>>().join(" ");
            for (i, wartosc) in [wart_title, wart_desc, wart_can].into_iter().enumerate() {
                if !wartosc.is_empty() {
                    wartosci[i].dodaj(&wartosc, &rel);
                }
            }
        }
        let (bledy, ostrzezenia) = sekcje.podsumuj();
        suma_bledow += bledy;
        suma_ostrzezen += ostrzezenia;
        let mut mapa = Map::new();
        mapa.insert("plik".to_owned(), Value::String(rel));
        mapa.insert("trasa".to_owned(), Value::String(trasa_wart));
        sekcje.wypelnij_mape(&mut mapa);
        strony.push(Value::Object(mapa));
    }
    if strony.is_empty() {
        w.dodaj(
            Poziom::Errors,
            format!(
                "brak stron .html w {} (najpierw npm run build)",
                jarvo_fundament::sciezka::tekst_sciezki(&katalog)
            ),
        );
    }
    for (i, klucz) in ["title", "description", "canonical"].into_iter().enumerate() {
        for (wartosc, pliki) in &wartosci[i].0 {
            if pliki.len() > 1 {
                let przyklad: Vec<&str> = pliki.iter().take(5).map(String::as_str).collect();
                w.dodaj(
                    Poziom::Errors,
                    format!(
                        "ten sam {klucz} na {} stronach ({}): {}",
                        pliki.len(),
                        przyklad.join(", "),
                        system::repr_napisu(&skroc_znaki(wartosc, 90))
                    ),
                );
            }
        }
    }
    if !system::pathlib(katalog.join("404.html").as_os_str()).is_file() {
        w.dodaj(
            Poziom::Errors,
            "brak 404.html (własna strona błędu: src/pages/404.astro)",
        );
    }
    let robots = system::pathlib(katalog.join("robots.txt").as_os_str());
    if !robots.is_file() {
        w.dodaj(Poziom::Errors, "brak robots.txt (public/robots.txt)");
    } else {
        let tekst = czytaj_tekst_zastepczo(&robots)?;
        for (poziom, komunikat) in ocen_robots_komunikaty(&tekst) {
            w.dodaj(poziom, komunikat);
        }
    }
    let llms = system::pathlib(katalog.join("llms.txt").as_os_str());
    if !llms.is_file() {
        w.dodaj(
            Poziom::Errors,
            "brak llms.txt (public/llms.txt, szablon: audyt-strony/references/widocznosc.md)",
        );
    } else {
        let tekst = czytaj_tekst_zastepczo(&llms)?;
        for (poziom, komunikat) in ocen_llms_komunikaty(&tekst) {
            w.dodaj(poziom, komunikat);
        }
    }
    let mut kandydaci: Vec<String> = Vec::new();
    let wpisy = fs::read_dir(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, &katalog))?;
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if nazwa.starts_with("sitemap") && nazwa.ends_with(".xml") {
            kandydaci.push(nazwa);
        }
    }
    kandydaci.sort();
    let mut mapy: Vec<PathBuf> = Vec::new();
    for nazwa in kandydaci {
        let p = system::pathlib(katalog.join(&nazwa).as_os_str());
        let dane = przenosne::czytaj(&p, 10)?;
        if jest_mapa(&dane) {
            mapy.push(p);
        }
    }
    if mapy.is_empty() {
        w.dodaj(
            Poziom::Errors,
            "brak sitemap (sitemap-index.xml z @astrojs/sitemap albo sitemap.xml) z <urlset>/<sitemapindex>",
        );
    } else {
        let nazwy: Vec<String> = mapy
            .iter()
            .map(|p| system::nazwa(p).to_string_lossy().into_owned())
            .collect();
        w.dodaj(Poziom::Info, format!("sitemap: {}", nazwy.join(", ")));
        let mut w_mapie = std::collections::HashSet::new();
        for m in &mapy {
            let tekst = czytaj_tekst_zastepczo(m)?;
            for cap in RE_LOC.captures_iter(&tekst) {
                if let Some(loc) = cap.get(1) {
                    w_mapie.insert(normuj(&urlsplit(loc.as_str()).path));
                }
            }
        }
        let poza: Vec<String> = trasy
            .iter()
            .filter(|(_, tr)| !w_mapie.contains(&normuj(tr)))
            .map(|(rel, _)| rel.clone())
            .collect();
        if !poza.is_empty() {
            w.dodaj(
                Poziom::Warnings,
                format!(
                    "{} stron poza sitemapą, np. {}",
                    poza.len(),
                    repr_lista(poza.iter().take(5).map(String::as_str))
                ),
            );
        }
    }
    let liczba_stron = strony.len();
    let mut wynik = Map::new();
    wynik.insert("witryna".to_owned(), w.do_wartosci());
    wynik.insert("strony".to_owned(), Value::Array(strony));
    let mut summary = Map::new();
    summary.insert("errors".to_owned(), Value::from(w.errors.len() + suma_bledow));
    summary.insert("warnings".to_owned(), Value::from(w.warnings.len() + suma_ostrzezen));
    summary.insert("strony".to_owned(), Value::from(liczba_stron));
    wynik.insert("summary".to_owned(), Value::Object(summary));
    Ok(Value::Object(wynik))
}

fn dlugosc(s: &str) -> usize {
    s.chars().count()
}

fn linie_uzycia(partie: &[&str], wciecie: usize, prefiks: Option<&str>, szerokosc: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut biezaca: Vec<&str> = Vec::new();
    let mut dl = match prefiks {
        Some(p) => dlugosc(p).saturating_sub(1),
        None => wciecie.saturating_sub(1),
    };
    for czesc in partie {
        let d = dlugosc(czesc);
        if dl + 1 + d > szerokosc && !biezaca.is_empty() {
            linie.push(format!("{}{}", " ".repeat(wciecie), biezaca.join(" ")));
            biezaca.clear();
            dl = wciecie.saturating_sub(1);
        }
        biezaca.push(czesc);
        dl += d + 1;
    }
    if !biezaca.is_empty() {
        linie.push(format!("{}{}", " ".repeat(wciecie), biezaca.join(" ")));
    }
    if prefiks.is_some() && !linie.is_empty() {
        let pierwsza = &mut linie[0];
        if pierwsza.len() >= wciecie {
            *pierwsza = pierwsza[wciecie..].to_owned();
        }
    }
    linie
}

const PREFIX_UZYCIE: &str = "usage: ";
const OPT_PARTY: [&str; 5] = [
    "[-h]",
    "[--json]",
    "[--base-url BASE_URL]",
    "[--podglad]",
    "[--dir DIR]",
];
const POZ_PARTY: [&str; 1] = ["[target]"];

fn formatuj_usage(prog: &str, szerokosc: usize) -> String {
    let pelne = format!("{prog} {} {}", OPT_PARTY.join(" "), POZ_PARTY.join(" "));
    if dlugosc(PREFIX_UZYCIE) + dlugosc(&pelne) <= szerokosc {
        return format!("{PREFIX_UZYCIE}{pelne}");
    }
    let prog_len = dlugosc(prog);
    if 4 * (dlugosc(PREFIX_UZYCIE) + prog_len) <= 3 * szerokosc {
        let wciecie = dlugosc(PREFIX_UZYCIE) + prog_len + 1;
        let mut partie_opt: Vec<&str> = Vec::with_capacity(6);
        partie_opt.push(prog);
        partie_opt.extend(OPT_PARTY);
        let mut linie = linie_uzycia(&partie_opt, wciecie, Some(PREFIX_UZYCIE), szerokosc);
        linie.extend(linie_uzycia(&POZ_PARTY, wciecie, None, szerokosc));
        let mut wynik = format!("{PREFIX_UZYCIE}{}", linie[0]);
        for linia in &linie[1..] {
            wynik.push('\n');
            wynik.push_str(linia);
        }
        wynik
    } else {
        let wciecie = dlugosc(PREFIX_UZYCIE);
        let wszystkie: Vec<&str> = OPT_PARTY.iter().chain(POZ_PARTY.iter()).copied().collect();
        let mut linie = linie_uzycia(&wszystkie, wciecie, None, szerokosc);
        if linie.len() > 1 {
            linie = linie_uzycia(&OPT_PARTY, wciecie, None, szerokosc);
            linie.extend(linie_uzycia(&POZ_PARTY, wciecie, None, szerokosc));
        }
        let mut wynik = format!("{PREFIX_UZYCIE}{prog}");
        for linia in &linie {
            wynik.push('\n');
            wynik.push_str(linia);
        }
        wynik
    }
}

fn szerokosc() -> usize {
    let kolumny = std::env::var("COLUMNS")
        .ok()
        .and_then(|s| system::py_strip(&s).parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(80);
    kolumny.saturating_sub(2)
}

fn zawijaj(tekst: &str, szerokosc: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut biezaca = String::new();
    for slowo in tekst.split_whitespace() {
        if biezaca.is_empty() {
            biezaca.push_str(slowo);
        } else if dlugosc(&biezaca) + 1 + dlugosc(slowo) <= szerokosc {
            biezaca.push(' ');
            biezaca.push_str(slowo);
        } else {
            linie.push(std::mem::take(&mut biezaca));
            biezaca.push_str(slowo);
        }
    }
    if !biezaca.is_empty() {
        linie.push(biezaca);
    }
    if linie.is_empty() {
        linie.push(String::new());
    }
    linie
}

fn linia_akcji(inv: &str, help: Option<&str>, help_col: usize, szer_tekstu: usize) -> String {
    match help {
        None => format!("  {inv}\n"),
        Some(tekst) => {
            let linie = zawijaj(tekst, szer_tekstu);
            let mut wynik = String::new();
            let dl = dlugosc(inv);
            if 2 + dl + 2 <= help_col {
                wynik.push_str(&format!("  {inv}{}{}\n", " ".repeat(help_col - 2 - dl), linie[0]));
            } else {
                wynik.push_str(&format!("  {inv}\n{}{}\n", " ".repeat(help_col), linie[0]));
            }
            for linia in &linie[1..] {
                wynik.push_str(&format!("{}{linia}\n", " ".repeat(help_col)));
            }
            wynik
        }
    }
}

fn pomoc(prog: &str) -> String {
    let szerokosc = szerokosc();
    let usage = formatuj_usage(prog, szerokosc);
    let mut wynik = format!("{usage}\n\n{OPIS_MODULU}\n");
    wynik.push_str("positional arguments:\n");
    let akcje_poz: [(&str, Option<&str>); 1] = [("target", Some("adres http(s) albo plik .html"))];
    let akcje_opt: [(&str, Option<&str>); 5] = [
        ("-h, --help", Some("show this help message and exit")),
        ("--json", None),
        (
            "--base-url BASE_URL",
            Some(
                "adres strony: przy pliku włącza crawl i pobranie obrazu OG; przy --dir adres produkcyjny dla \
                 canonical",
            ),
        ),
        (
            "--podglad",
            Some("adres podglądu: noindex i canonical na domenie produkcyjnej to tylko info"),
        ),
        (
            "--dir DIR",
            Some("katalog buildu (np. dist): wszystkie strony i kontrole całej witryny"),
        ),
    ];
    let max_inv = akcje_poz
        .iter()
        .chain(akcje_opt.iter())
        .map(|(inv, _)| dlugosc(inv))
        .max()
        .unwrap_or(0);
    let help_col = (2 + max_inv + 2).min(szerokosc.saturating_sub(11).max(12));
    let szer_tekstu = szerokosc.saturating_sub(help_col).max(10);
    for (inv, help) in akcje_poz {
        wynik.push_str(&linia_akcji(inv, help, help_col, szer_tekstu));
    }
    wynik.push_str("\noptions:\n");
    for (inv, help) in akcje_opt {
        wynik.push_str(&linia_akcji(inv, help, help_col, szer_tekstu));
    }
    wynik
}

fn blad_argumentow(prog: &str, komunikat: &str) -> WynikMain {
    let szerokosc = szerokosc();
    let usage = formatuj_usage(prog, szerokosc);
    WynikMain::BladArgumentow(format!("{usage}\n{prog}: error: {komunikat}\n"))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opcja {
    Pomoc,
    Json,
    BaseUrl,
    Podglad,
    Dir,
}

const OPCJE_DLUGIE: [(&str, Opcja); 5] = [
    ("--help", Opcja::Pomoc),
    ("--json", Opcja::Json),
    ("--base-url", Opcja::BaseUrl),
    ("--podglad", Opcja::Podglad),
    ("--dir", Opcja::Dir),
];

fn dopasuj_dluga(nazwa: &str) -> Result<Option<Opcja>, Vec<&'static str>> {
    if let Some((_, opcja)) = OPCJE_DLUGIE.iter().find(|(pelna, _)| *pelna == nazwa) {
        return Ok(Some(*opcja));
    }
    if !nazwa.starts_with("--") || nazwa.len() <= 2 {
        return Ok(None);
    }
    let pasujace: Vec<&'static str> = OPCJE_DLUGIE
        .iter()
        .map(|(pelna, _)| *pelna)
        .filter(|pelna| pelna.starts_with(nazwa))
        .collect();
    match pasujace.len() {
        0 => Ok(None),
        1 => Ok(OPCJE_DLUGIE
            .iter()
            .find(|(pelna, _)| *pelna == pasujace[0])
            .map(|(_, opcja)| *opcja)),
        _ => Err(pasujace),
    }
}

#[derive(Debug, Default)]
struct Opcje {
    target: Option<String>,
    json: bool,
    base_url: Option<String>,
    podglad: bool,
    dir: Option<String>,
}

fn wyglada_na_liczbe_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    let mut ma_cyfre = false;
    let mut kropka = false;
    for z in reszta.chars() {
        if z.is_ascii_digit() {
            ma_cyfre = true;
        } else if z == '.' && !kropka {
            kropka = true;
        } else {
            return false;
        }
    }
    ma_cyfre
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.starts_with('-') && s.len() > 1 && !wyglada_na_liczbe_ujemna(s)
}

fn wartosc_opcji(
    nazwa_bledu: &str,
    wbudowana: Option<String>,
    argv: &[String],
    i: &mut usize,
    prog: &str,
) -> Result<String, WynikMain> {
    if let Some(wartosc) = wbudowana {
        return Ok(wartosc);
    }
    let Some(nastepny) = argv.get(*i) else {
        return Err(blad_argumentow(
            prog,
            &format!("argument {nazwa_bledu}: expected one argument"),
        ));
    };
    if wyglada_na_opcje(nastepny) {
        return Err(blad_argumentow(
            prog,
            &format!("argument {nazwa_bledu}: expected one argument"),
        ));
    }
    *i += 1;
    Ok(nastepny.clone())
}

fn parsuj_argumenty(argv: &[String], prog: &str) -> Result<Opcje, WynikMain> {
    let mut opcje = Opcje::default();
    let mut extras: Vec<String> = Vec::new();
    let mut po_kreskach = false;
    let mut i = 0usize;
    while i < argv.len() {
        let arg = argv[i].clone();
        i += 1;
        if po_kreskach {
            if opcje.target.is_none() {
                opcje.target = Some(arg);
            } else {
                extras.push(arg);
            }
            continue;
        }
        if arg == "--" {
            po_kreskach = true;
            continue;
        }
        if arg.starts_with("--") && arg.len() > 2 {
            let (nazwa, wbudowana) = match arg.split_once('=') {
                Some((n, w)) => (n, Some(w.to_owned())),
                None => (arg.as_str(), None),
            };
            let opcja = match dopasuj_dluga(nazwa) {
                Ok(Some(opcja)) => opcja,
                Ok(None) => {
                    extras.push(arg);
                    continue;
                }
                Err(pasujace) => {
                    return Err(blad_argumentow(
                        prog,
                        &format!("ambiguous option: {arg} could match {}", pasujace.join(", ")),
                    ));
                }
            };
            match opcja {
                Opcja::Pomoc => {
                    if let Some(wartosc) = wbudowana {
                        return Err(blad_argumentow(
                            prog,
                            &format!(
                                "argument -h/--help: ignored explicit argument {}",
                                system::repr_napisu(&wartosc)
                            ),
                        ));
                    }
                    return Err(WynikMain::Pomoc(pomoc(prog)));
                }
                Opcja::Json => {
                    if let Some(wartosc) = wbudowana {
                        return Err(blad_argumentow(
                            prog,
                            &format!(
                                "argument --json: ignored explicit argument {}",
                                system::repr_napisu(&wartosc)
                            ),
                        ));
                    }
                    opcje.json = true;
                }
                Opcja::Podglad => {
                    if let Some(wartosc) = wbudowana {
                        return Err(blad_argumentow(
                            prog,
                            &format!(
                                "argument --podglad: ignored explicit argument {}",
                                system::repr_napisu(&wartosc)
                            ),
                        ));
                    }
                    opcje.podglad = true;
                }
                Opcja::BaseUrl => {
                    opcje.base_url = Some(wartosc_opcji("--base-url", wbudowana, argv, &mut i, prog)?);
                }
                Opcja::Dir => {
                    opcje.dir = Some(wartosc_opcji("--dir", wbudowana, argv, &mut i, prog)?);
                }
            }
            continue;
        }
        if arg.starts_with('-') && arg.len() > 1 && !wyglada_na_liczbe_ujemna(&arg) {
            if arg.starts_with("-h") {
                return Err(WynikMain::Pomoc(pomoc(prog)));
            }
            extras.push(arg);
            continue;
        }
        if opcje.target.is_none() {
            opcje.target = Some(arg);
        } else {
            extras.push(arg);
        }
    }
    if !extras.is_empty() {
        return Err(blad_argumentow(
            prog,
            &format!("unrecognized arguments: {}", extras.join(" ")),
        ));
    }
    Ok(opcje)
}

fn wypisz_sekcje(r: &Value, prefiks: &str, poziomy: &[Poziom], tekst: &mut String) {
    let Some(mapa) = r.as_object() else {
        return;
    };
    for sekcja in SEKCJE {
        let Some(w) = mapa.get(sekcja).and_then(Value::as_object) else {
            continue;
        };
        for poziom in poziomy {
            if let Some(Value::Array(lista)) = w.get(poziom.klucz()) {
                for komunikat in lista {
                    if let Some(komunikat) = komunikat.as_str() {
                        tekst.push_str(&format!("{prefiks}[{sekcja}] {}: {komunikat}\n", poziom.nazwa()));
                    }
                }
            }
        }
    }
}

fn liczba_pola(v: &Value, klucz: &str) -> i64 {
    v.get(klucz).and_then(Value::as_i64).unwrap_or(0)
}

fn format_wynik_dir(result: &Value) -> String {
    let mut tekst = String::new();
    if let Some(strony) = result.get("strony").and_then(Value::as_array) {
        for s in strony {
            let summary = s.get("summary").cloned().unwrap_or(Value::Null);
            if liczba_pola(&summary, "errors") != 0 || liczba_pola(&summary, "warnings") != 0 {
                let plik = s.get("plik").and_then(Value::as_str).unwrap_or("");
                let trasa = s.get("trasa").and_then(Value::as_str).unwrap_or("");
                tekst.push_str(&format!("== {plik} ({trasa})\n"));
                wypisz_sekcje(s, "", &[Poziom::Errors, Poziom::Warnings], &mut tekst);
            }
        }
    }
    if let Some(witryna) = result.get("witryna").and_then(Value::as_object) {
        for poziom in [Poziom::Errors, Poziom::Warnings, Poziom::Info] {
            if let Some(Value::Array(lista)) = witryna.get(poziom.klucz()) {
                for komunikat in lista {
                    if let Some(komunikat) = komunikat.as_str() {
                        tekst.push_str(&format!("[witryna] {}: {komunikat}\n", poziom.nazwa()));
                    }
                }
            }
        }
    }
    let sm = result.get("summary").cloned().unwrap_or(Value::Null);
    tekst.push_str(&format!(
        "PODSUMOWANIE: {} stron, {} błędów, {} ostrzeżeń (info dla stron: --json)\n",
        liczba_pola(&sm, "strony"),
        liczba_pola(&sm, "errors"),
        liczba_pola(&sm, "warnings")
    ));
    tekst
}

fn format_wynik_strony(result: &Value) -> String {
    let mut tekst = String::new();
    wypisz_sekcje(
        result,
        "",
        &[Poziom::Errors, Poziom::Warnings, Poziom::Info],
        &mut tekst,
    );
    let sm = result.get("summary").cloned().unwrap_or(Value::Null);
    tekst.push_str(&format!(
        "PODSUMOWANIE: {} błędów, {} ostrzeżeń\n",
        liczba_pola(&sm, "errors"),
        liczba_pola(&sm, "warnings")
    ));
    tekst
}

pub fn main_z_pobieraniem(
    argv: &[String],
    prog: &str,
    pobieranie: &mut dyn Pobieranie,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, BladSeo> {
    let opcje = match parsuj_argumenty(argv, prog) {
        Ok(opcje) => opcje,
        Err(wyjscie) => return Ok(wyjscie),
    };
    let target_truthy = opcje.target.as_deref().is_some_and(|s| !s.is_empty());
    let dir_truthy = opcje.dir.as_deref().is_some_and(|s| !s.is_empty());
    if target_truthy == dir_truthy {
        return Ok(blad_argumentow(
            prog,
            "podaj adres albo plik .html, albo --dir <katalog buildu>",
        ));
    }
    if dir_truthy {
        let dir = opcje.dir.clone().unwrap_or_default();
        let sciezka = system::pathlib(std::ffi::OsStr::new(&dir));
        if !sciezka.is_dir() {
            return Ok(blad_argumentow(prog, &format!("--dir: {dir} nie jest katalogiem")));
        }
        let result = check_dir(&sciezka, opcje.base_url.as_deref(), opcje.podglad, przerwanie)?;
        let tekst = if opcje.json {
            format!("{}\n", dumps(&result, false, false, Some(1)))
        } else {
            format_wynik_dir(&result)
        };
        let errors = liczba_pola(&result.get("summary").cloned().unwrap_or(Value::Null), "errors");
        return Ok(WynikMain::Wynik {
            tekst,
            kod: if errors > 0 { 1 } else { 0 },
        });
    }
    let target = opcje.target.clone().unwrap_or_default();
    let (html, url) = if target.starts_with("http") {
        let o = pobieranie.pobierz(&target, None, przerwanie)?;
        if o.status >= 400 || o.status == 0 {
            let mut mapa = Map::new();
            mapa.insert("error".to_owned(), Value::String(opis(o.status)));
            let tekst = format!("{}\n", dumps(&Value::Object(mapa), true, false, None));
            return Ok(WynikMain::Wynik { tekst, kod: 1 });
        }
        let html = o.tekst();
        let url = if o.url.is_empty() {
            target.clone()
        } else {
            o.url.clone()
        };
        (html, Some(url))
    } else {
        let sciezka = system::pathlib(std::ffi::OsStr::new(&target));
        let html = czytaj_tekst_zastepczo(&sciezka)?;
        (html, opcje.base_url.clone())
    };
    let ma_siec = url.as_deref().is_some_and(|u| !u.is_empty() && u.starts_with("http"));
    let mut result = check_z_pobieraniem(&html, url.as_deref(), opcje.podglad, false, pobieranie, przerwanie)?;
    if !ma_siec
        && let Some(Value::Object(mapa)) = result.get_mut("crawl")
        && let Some(Value::Array(lista)) = mapa.get_mut("info")
    {
        lista.push(Value::String(BEZ_SIECI.to_owned()));
    }
    let tekst = if opcje.json {
        format!("{}\n", dumps(&result, false, false, Some(1)))
    } else {
        format_wynik_strony(&result)
    };
    let errors = liczba_pola(&result.get("summary").cloned().unwrap_or(Value::Null), "errors");
    Ok(WynikMain::Wynik {
        tekst,
        kod: if errors > 0 { 1 } else { 0 },
    })
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut b = vec![0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];
        b.extend_from_slice(&[0, 0, 0, 13, b'I', b'H', b'D', b'R']);
        b.extend_from_slice(&w.to_be_bytes());
        b.extend_from_slice(&h.to_be_bytes());
        b.extend_from_slice(&[8, 2, 0, 0, 0]);
        b
    }

    fn webp_vp8x(w: u32, h: u32) -> Vec<u8> {
        let mut b = vec![0u8; 30];
        b[..4].copy_from_slice(b"RIFF");
        b[8..12].copy_from_slice(b"WEBP");
        b[12..16].copy_from_slice(b"VP8X");
        let w = (w - 1).to_le_bytes();
        let h = (h - 1).to_le_bytes();
        b[24..27].copy_from_slice(&w[..3]);
        b[27..30].copy_from_slice(&h[..3]);
        b
    }

    fn webp_vp8l(w: u32, h: u32) -> Vec<u8> {
        let mut b = vec![0u8; 30];
        b[..4].copy_from_slice(b"RIFF");
        b[8..12].copy_from_slice(b"WEBP");
        b[12..16].copy_from_slice(b"VP8L");
        let bits = (w - 1) | ((h - 1) << 14);
        b[21..25].copy_from_slice(&bits.to_le_bytes());
        b
    }

    fn webp_vp8(w: u32, h: u32) -> Vec<u8> {
        let mut b = vec![0u8; 30];
        b[0..4].copy_from_slice(b"RIFF");
        b[8..12].copy_from_slice(b"WEBP");
        b[12..16].copy_from_slice(b"VP8 ");
        b[26..28].copy_from_slice(&(w as u16).to_le_bytes());
        b[28..30].copy_from_slice(&(h as u16).to_le_bytes());
        b
    }

    #[test]
    fn wymiary_obrazu_webp_i_uszkodzone() {
        assert_eq!(wymiary_obrazu(&png(1200, 630)), Some((1200, 630)));
        assert_eq!(wymiary_obrazu(&webp_vp8x(1200, 630)), Some((1200, 630)));
        assert_eq!(wymiary_obrazu(&webp_vp8l(320, 200)), Some((320, 200)));
        assert_eq!(wymiary_obrazu(&webp_vp8(640, 480)), Some((640, 480)));
        let mut zly = png(10, 10);
        zly.truncate(23);
        assert_eq!(wymiary_obrazu(&zly), None);
        let mut jpeg = vec![0xff, 0xd8, 0xff, 0xc0, 0, 17, 8, 0, 50, 0, 100];
        jpeg.extend_from_slice(&[0; 10]);
        assert_eq!(wymiary_obrazu(&jpeg), Some((100, 50)));
        assert_eq!(wymiary_obrazu(b"\xff\xd8\xff\xc0"), None);
        let mut webp_zly = webp_vp8x(10, 10);
        webp_zly[12..16].copy_from_slice(b"XXXX");
        assert_eq!(wymiary_obrazu(&webp_zly), None);
    }

    #[test]
    fn urlsplit_unquote_i_trasy() {
        let sp = urlsplit("HTTPS://Example.COM:8443/a/b?x=1#frag");
        assert_eq!(sp.scheme, "https");
        assert_eq!(sp.netloc, "Example.COM:8443");
        assert_eq!(sp.path, "/a/b");
        assert_eq!(sp.query, "x=1");
        assert_eq!(sp.fragment, "frag");
        let sp = urlsplit("mailto:a@b?x=1");
        assert_eq!(sp.scheme, "mailto");
        assert_eq!(sp.netloc, "");
        assert_eq!(sp.path, "a@b");
        assert_eq!(sp.query, "x=1");
        assert_eq!(urlsplit("//cdn.example/a").netloc, "cdn.example");
        assert_eq!(unquote("a%2Fb%20c"), "a/b c");
        assert_eq!(unquote("%ZZ%FF"), "%ZZ\u{fffd}");
        assert_eq!(trasa("index.html"), "/");
        assert_eq!(trasa("oferta/index.html"), "/oferta/");
        assert_eq!(trasa("kontakt.html"), "/kontakt");
        assert_eq!(normuj("/oferta/index.html/"), "/oferta/index.html");
        assert_eq!(normuj("/oferta/index.html"), "/oferta");
        assert_eq!(normuj("myindex.html"), "my");
        assert!(bezwzgledny("https://x.pl/a"));
        assert!(!bezwzgledny("https:///a"));
        assert!(!bezwzgledny("/a"));
        assert_eq!(odpowiedz_tekst(b"\xb1", "text/plain; charset=iso-8859-2"), "ą");
        assert_eq!(odpowiedz_tekst(b"\x80", "text/html; charset=windows-1252"), "€");
        assert_eq!(odpowiedz_tekst(b"\xff", "text/plain; charset=nie-znany"), "\u{fffd}");
    }

    #[test]
    fn parser_html_encje_svg_i_jsonld() {
        let html = r#"<!doctype html>
<html lang="pl"><head>
<title>Strona &amp; opisy</title>
<meta name="description" content="Opis &amp; dłuższy">
<meta name="viewport" content="width=device-width">
<script type="application/ld+json">{"@context":"https://schema.org","@graph":[{"@type":"Organization"},{"@type":["Product","Thing"]}]}</script>
</head><body>
<svg><title>wykres</title><svg/><title>drugi</title></svg>
<header role="banner"></header><div role="main">
<h1>A&nbsp;B</h1>
<img src="a.webp" alt="zdjęcie" width="10" height="20">
<img src="b.webp" alt="&amp; opis">
</div></body></html>"#;
        let mut sp = StronaParsera::nowy();
        sp.wczytaj(html, false);
        let p = &sp.strona;
        assert_eq!(p.title, "Strona & opisy");
        assert_eq!(p.scripts_ld.len(), 1);
        assert_eq!(p.licznik_landmarku("main"), 1);
        assert_eq!(p.licznik_landmarku("header"), 1);
        assert_eq!(p.headings, vec![("h1".to_owned(), "A B".to_owned())]);
        assert_eq!(attr_tekst(p.imgs.first().unwrap(), "alt"), Some("zdjęcie"));
        assert_eq!(attr_tekst(p.imgs.get(1).unwrap(), "alt"), Some("& opis"));
        assert_eq!(p.html_attrs.get("lang").and_then(Value::as_str), Some("pl"));
        assert_eq!(
            unescape_html("&amp; &lt; &gt; &#65; &#x41; &nie-ma; &amp"),
            "& < > A A &nie-ma; &"
        );
        assert_eq!(unescape_attr("a&amp;b &amp c &amp= d"), "a&b & c &amp= d");
    }

    #[test]
    fn robots_llms_i_mapa_granice() {
        assert!(matches!(
            ocen_robots_komunikaty("<!DOCTYPE html><html></html>").first(),
            Some((Poziom::Errors, tekst)) if tekst.contains("zwraca HTML")
        ));
        assert!(matches!(
            ocen_robots_komunikaty("User-agent: *\nDisallow: /\n").first(),
            Some((Poziom::Errors, tekst)) if tekst.contains("blokuje całą stronę")
        ));
        let blok_inny = "User-agent: *\nDisallow: /a\nUser-agent: Bot\nDisallow: /\nSitemap: https://x.pl/s.xml\n";
        assert!(ocen_robots_komunikaty(blok_inny).is_empty());
        assert!(matches!(
            ocen_robots_komunikaty("User-agent: *\nAllow: /\n").first(),
            Some((Poziom::Warnings, tekst)) if tekst.contains("bez wpisu Sitemap")
        ));
        assert!(ocen_llms_komunikaty("  \n# Nazwa\n").is_empty());
        assert!(matches!(
            ocen_llms_komunikaty("Nazwa\n").first(),
            Some((Poziom::Errors, tekst)) if tekst.contains("llms.txt nie zaczyna")
        ));
        assert!(jest_mapa(b"<urlset>"));
        assert!(jest_mapa(b"<sitemapindex xmlns=\"x\">"));
        assert!(!jest_mapa(b"<urlsetx>"));
        assert!(!jest_mapa(b"</urlset>"));
    }

    #[test]
    fn jsonld_bledny_i_typy() {
        let html = r#"<html lang="pl"><head><title>Dobra strona z tytułem</title>
<meta name="description" content="Opis strony, który jest wystarczająco długi, żeby zmieścić się w zalecanym zakresie siedemdziesięciu do stu sześćdziesięciu znaków.">
<link rel="canonical" href="https://nova.example/a">
<meta name="viewport" content="width=device-width"><link rel="icon" href="/f.svg">
<meta property="og:title" content="T"><meta property="og:image" content="https://nova.example/o.png">
<meta name="twitter:card" content="summary_large_image">
<script type="application/ld+json">{zly json</script>
</head><body><header></header><nav></nav><main><h1>Tytuł</h1></main><footer></footer></body></html>"#;
        let r = check_z_pobieraniem(html, None, false, false, &mut PobieranieNatywne, &mut || Ok(())).unwrap();
        let jsonld = &r["jsonld"]["errors"][0];
        assert_eq!(
            jsonld.as_str().unwrap(),
            "niepoprawny JSON-LD: Expecting property name enclosed in double quotes: line 1 column 2 (char 1)"
        );
    }

    fn strona_html(tytul: &str, canonical: &str, og: &str) -> String {
        let opis = format!(
            "Opis strony testowej {tytul}, który ma długość mieszczącą się w zalecanym zakresie i jest poprawny."
        );
        format!(
            r##"<html lang="pl"><head><title>{tytul}</title>
<meta name="description" content="{opis}">
<link rel="canonical" href="{canonical}"><meta name="viewport" content="width=device-width">
<link rel="icon" href="/favicon.svg"><link rel="apple-touch-icon" href="/a.png">
<link rel="manifest" href="/m.webmanifest"><meta name="theme-color" content="#111">
<script type="application/ld+json">{{"@context":"https://schema.org","@type":"Organization"}}</script>
<meta property="og:title" content="T"><meta property="og:description" content="D">
<meta property="og:image" content="{og}"><meta property="og:url" content="{canonical}">
<meta property="og:type" content="website"><meta name="twitter:card" content="summary_large_image">
</head><body><header><nav><a href="/">Start</a><a href="/a/">A</a><a href="/b/">B</a></nav></header>
<main><h1>Tytuł strony</h1><img src="/og.png" alt="Opis obrazu" width="10" height="10"></main><footer>Stopka</footer></body></html>"##
        )
    }

    #[test]
    fn check_dir_wykrywa_bledy_i_og() {
        let t = Katalog::nowy();
        let dist = t.sciezka().join("dist");
        fs::create_dir_all(dist.join("a")).unwrap();
        fs::write(
            dist.join("index.html"),
            strona_html(
                "Strona główna Nova",
                "https://nova.example/",
                "https://nova.example/og.png",
            ),
        )
        .unwrap();
        fs::write(
            dist.join("a/index.html"),
            strona_html(
                "Podstrona A Nova",
                "https://nova.example/a/",
                "https://nova.example/og.png",
            ),
        )
        .unwrap();
        fs::write(
            dist.join("404.html"),
            strona_html(
                "Nie ma strony Nova",
                "https://nova.example/404",
                "https://nova.example/og.png",
            )
            .replace("<link rel=\"canonical\" href=\"https://nova.example/404\">", "")
            .replace("<head>", "<head><meta name=\"robots\" content=\"noindex\">"),
        )
        .unwrap();
        fs::write(
            dist.join("robots.txt"),
            "User-agent: *\nAllow: /\nSitemap: https://nova.example/s.xml\n",
        )
        .unwrap();
        fs::write(dist.join("llms.txt"), "# Nova\n").unwrap();
        fs::write(
            dist.join("sitemap-0.xml"),
            "<urlset><url><loc>https://nova.example/</loc></url><url><loc>https://nova.example/a/</loc></url></urlset>",
        )
        .unwrap();
        fs::write(dist.join("og.png"), png(1200, 630)).unwrap();
        let r = check_dir(&dist, Some("https://nova.example"), false, &mut || Ok(())).unwrap();
        assert_eq!(r["summary"]["errors"].as_i64(), Some(0), "{r}");
        assert_eq!(r["summary"]["warnings"].as_i64(), Some(0), "{r}");
        assert_eq!(r["summary"]["strony"].as_i64(), Some(3));

        fs::write(
            dist.join("b.html"),
            strona_html(
                "Podstrona A Nova",
                "https://inna.example/b",
                "https://nova.example/brak.png",
            ),
        )
        .unwrap();
        fs::remove_file(dist.join("404.html")).unwrap();
        let r = check_dir(&dist, Some("https://nova.example"), false, &mut || Ok(())).unwrap();
        let tekst = r.to_string();
        assert!(tekst.contains("ten sam title na 2 stronach"));
        assert!(tekst.contains("brak 404.html"));
        assert!(tekst.contains("canonical na hoście inna.example"));
        assert!(tekst.contains("obraz OG /brak.png nie istnieje w dist/"));
        let brak = check_dir(&t.sciezka().join("nie-ma"), None, false, &mut || Ok(()));
        assert!(matches!(brak, Err(BladSeo::Rdzen(Blad::System { .. }))));
    }

    #[test]
    fn przerwanie_przerywa_check_dir() {
        let t = Katalog::nowy();
        let dist = t.sciezka().join("dist");
        fs::create_dir_all(&dist).unwrap();
        fs::write(
            dist.join("index.html"),
            strona_html("Tytuł strony testowej", "https://x.pl/", "https://x.pl/o.png"),
        )
        .unwrap();
        let mut licznik = 0;
        let mut przerwanie = || {
            licznik += 1;
            Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"))
        };
        let wynik = check_dir(&dist, None, false, &mut przerwanie);
        assert!(matches!(wynik, Err(BladSeo::Przerwanie(e)) if e.kind() == io::ErrorKind::Interrupted));
        assert_eq!(licznik, 1);
    }

    struct FakePobieranie {
        odpowiedzi: Vec<Odpowiedz>,
    }

    impl Pobieranie for FakePobieranie {
        fn pobierz(
            &mut self,
            url: &str,
            limit: Option<i64>,
            _przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Odpowiedz, BladSeo> {
            let mut o = self.odpowiedzi.remove(0);
            o.url = url.to_owned();
            if let Some(limit) = limit {
                o.tresc.truncate(limit as usize);
            }
            Ok(o)
        }
    }

    #[test]
    fn main_argumenty_i_bledy() {
        let mut puste = PobieranieNatywne;
        let mut brak = || Ok(());
        let wynik = main_z_pobieraniem(&[], "seo_check.py", &mut puste, &mut brak).unwrap();
        assert!(matches!(wynik, WynikMain::BladArgumentow(t) if t.contains("podaj adres albo plik .html")));
        let wynik = main_z_pobieraniem(
            &["--dir".to_owned(), "/nie-ma-takiego".to_owned()],
            "seo_check.py",
            &mut puste,
            &mut brak,
        )
        .unwrap();
        assert!(matches!(wynik, WynikMain::BladArgumentow(t) if t.contains("nie jest katalogiem")));
        let wynik = main_z_pobieraniem(&["--help".to_owned()], "seo_check.py", &mut puste, &mut brak).unwrap();
        assert!(
            matches!(wynik, WynikMain::Pomoc(t) if t.contains("usage: seo_check.py") && t.contains("Kontrola SEO"))
        );

        let mut fake = FakePobieranie {
            odpowiedzi: vec![Odpowiedz {
                status: 404,
                typ: "text/html".to_owned(),
                tresc: b"<html><title>Nie ma</title></html>".to_vec(),
                url: String::new(),
            }],
        };
        let wynik = main_z_pobieraniem(
            &["https://nova.example/brak".to_owned()],
            "seo_check.py",
            &mut fake,
            &mut brak,
        )
        .unwrap();
        assert!(matches!(wynik, WynikMain::Wynik { tekst, kod: 1 } if tekst.contains("\"error\": \"HTTP 404\"")));
    }

    #[test]
    fn pobierz_waliduje_adres_i_blad_schematu() {
        let blad = pobierz_bez_przerwania("bez-adresu", 100).unwrap_err();
        assert!(matches!(
            blad,
            BladSeo::Rdzen(Blad::Komunikat { rodzaj: Rodzaj::ZlaWartosc, ref tekst })
                if tekst == "unknown url type: 'bez-adresu'"
        ));
        let o = pobierz_bez_przerwania("ftp://x/y", 100).unwrap();
        assert_eq!(o.status, 0);
        assert_eq!(o.tresc, b"<urlopen error unknown url type: ftp>".to_vec());
        let o = pobierz_bez_przerwania("http://", 100).unwrap();
        assert_eq!(o.status, 0);
        assert_eq!(o.tresc, b"<urlopen error no host given>".to_vec());
    }

    #[test]
    fn proxy_z_otoczenia_jak_urllib() {
        let ustaw =
            |pary: &[(&str, &str)], cgi| proxy_z_listy(pary.iter().map(|(k, v)| (k.to_string(), v.to_string())), cgi);
        let u = ustaw(
            &[
                ("HTTP_PROXY", "http://gorny:1"),
                ("http_proxy", "http://maly:2"),
                ("HTTPS_PROXY", "http://https:3"),
                ("NO_PROXY", "localhost, .example.com, 127.0.0.1:8080"),
            ],
            false,
        );
        assert_eq!(
            proxy_dla_adresu("http://x.test/a", &u).as_deref(),
            Some("http://maly:2")
        );
        assert_eq!(
            proxy_dla_adresu("https://x.test/a", &u).as_deref(),
            Some("http://https:3")
        );
        assert!(proxy_dla_adresu("http://localhost/a", &u).is_none());
        assert!(proxy_dla_adresu("https://sub.example.com/a", &u).is_none());
        assert!(proxy_dla_adresu("http://127.0.0.1:8080/a", &u).is_none());
        let cgi = ustaw(&[("HTTP_PROXY", "http://gorny:1")], true);
        assert!(proxy_dla_adresu("http://x.test/", &cgi).is_none());
        let gwiazda = ustaw(&[("HTTPS_PROXY", "http://p:1"), ("NO_PROXY", "*")], false);
        assert!(proxy_dla_adresu("https://x.test/", &gwiazda).is_none());
        let bez_schematu = ustaw(&[("HTTP_PROXY", "127.0.0.1:9")], false);
        assert_eq!(
            proxy_dla_adresu("http://x.test/", &bez_schematu).as_deref(),
            Some("http://127.0.0.1:9")
        );
        let tylko_all = ustaw(&[("ALL_PROXY", "http://all:4")], false);
        assert!(proxy_dla_adresu("http://x.test/", &tylko_all).is_none());
    }

    #[test]
    fn komunikat_bledu_pobierania_jak_urllib() {
        let opis = system::opis_bledu(111);
        let errno = format!("<urlopen error [{} 111] {opis}>", prefiks_errno());
        let refused = "http://127.0.0.1:1/: Connection Failed: Connection refused (os error 111)";
        assert_eq!(komunikat_z_tekstu_bledu(refused), errno);
        let dns = if cfg!(windows) {
            "<urlopen error [WinError 11001] getaddrinfo failed>".to_owned()
        } else {
            "<urlopen error [Errno -2] Name or service not known>".to_owned()
        };
        let dns_tekst = "Dns Failed: failed to lookup address information: Name or service not known";
        assert_eq!(komunikat_z_tekstu_bledu(dns_tekst), dns);
        assert_eq!(
            komunikat_z_tekstu_bledu("connection timed out"),
            "<urlopen error timed out>"
        );
        assert_eq!(komunikat_z_tekstu_bledu("dziwny błąd"), "<urlopen error dziwny błąd>");
    }

    #[test]
    fn losowa_sciezka_404_ma_osiem_znakow_hex() {
        let a = token_hex_4().unwrap();
        let b = token_hex_4().unwrap();
        assert_eq!(a.len(), 8);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_ne!(a, b);
    }

    #[cfg(unix)]
    #[test]
    fn check_dir_zbiera_dowiazanie_do_pliku_html() {
        use std::os::unix::fs::symlink;

        let t = Katalog::nowy();
        let dist = t.sciezka().join("dist");
        fs::create_dir_all(&dist).unwrap();
        let html = strona_html(
            "Strona główna Nova",
            "https://nova.example/",
            "https://nova.example/og.png",
        );
        fs::write(dist.join("index.html"), &html).unwrap();
        symlink(dist.join("index.html"), dist.join("link.html")).unwrap();
        let r = check_dir(&dist, Some("https://nova.example"), false, &mut || Ok(())).unwrap();
        let pliki: Vec<&str> = r["strony"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|s| s["plik"].as_str())
            .collect();
        assert!(pliki.contains(&"index.html"), "{pliki:?}");
        assert!(pliki.contains(&"link.html"), "{pliki:?}");
    }
}
