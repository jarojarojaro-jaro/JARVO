//! Natywne wejście skryptu `szybki_audyt.py` (profil `jarvo-web`): szybki audyt strony z lokalnej kopii.
//!
//! Sprawdza SEO (`jarvo_narzedzia::profiles_seo_check::check_dir`), obrazy, wagę strony głównej, linki wewnętrzne
//! i (opcjonalnie) zrzuty z lokalnego serwera 127.0.0.1 przez `screenshots.cjs`. Parser argparse jest
//! deklaratywny (`jarvo_argumenty::parsuj_skrypt`); wypisujemy te same teksty, pliki i kod wyjścia jak oryginał.

use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::{Duration, Instant};

use chrono::Local;
use regex::{Regex, RegexBuilder};

use jarvo_fundament::wzor_py::wzor_py;
use serde_json::{json, Map, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, repr_float, tekst_pythona, typ_pythona, zaokraglij};
use jarvo_fundament::proces;
use jarvo_fundament::sciezka::{rodzic_pathlib, tekst_sciezki, wzgledna, zlacz};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::profiles_eksperyment::parsuj_json_bajtow;
use jarvo_narzedzia::profiles_mobile_lib;
use jarvo_narzedzia::profiles_seo_check::{self, ParserHtml, Strona, Zdarzenie};
use jarvo_fundament::przenosne;

use crate::audit::{brak_chrome, chrome_path, katalog_skryptow_web, utf8};

const TITLE_MIN: i64 = 30;
const TITLE_MAX: i64 = 60;
const DESC_MIN: i64 = 70;
const DESC_MAX: i64 = 160;
const H1_NA_STRONE: i64 = 1;
const KB: i64 = 1024;
const OBRAZ_BLAD: i64 = 300 * KB;
const OBRAZ_STARY_UWAGA: i64 = 100 * KB;
const GLOWNA_UWAGA: i64 = 1024 * KB;
const GLOWNA_BLAD: i64 = 2048 * KB;
const SZER_TELEFON: i64 = 390;
const SZER_KOMPUTER: i64 = 1440;
const MONTAZ_SZER: i64 = 1600;
const ZRZUTY_LIMIT_S: i64 = 90;
const POPRAWEK: usize = 5;

const OBRAZY: [&str; 10] = [
    ".jpg", ".jpeg", ".png", ".gif", ".webp", ".avif", ".svg", ".bmp", ".tif", ".tiff",
];
const STARE_RASTRY: [&str; 7] = [".jpg", ".jpeg", ".png", ".gif", ".bmp", ".tif", ".tiff"];
const POMIJANE_KATALOGI: [&str; 2] = ["node_modules", "cgi-bin"];

const OPIS_CLI: &str = r#"Szybki audyt strony z lokalnej kopii (pierwszy audyt, podstawy): wynik w kilkadziesiąt sekund, raport na stronę.

    python3 szybki_audyt.py <katalog strony> [--out DIR] [--domena D] [--bez-zrzutow] [--json]

Bez sieci i bez Lighthouse/axe. Sprawdza:
  SEO      `seo_check.check_dir` (bez --base-url, bez sieci): title, description, H1, alt, canonical, lang, viewport,
           noindex, Open Graph, robots.txt, sitemap; długości title i description według progów niżej,
  obrazy   pliki obrazów w katalogu: liczba, waga, > 300 KB, stare formaty (JPEG/PNG/GIF) > 100 KB, 5 najcięższych,
  waga     strony głównej: index.html + lokalne CSS, JS i obrazy z niej (zastępczo za szybkość),
  linki    wewnętrzne <a href> wskazujące plik, którego nie ma w katalogu,
  telefon  `screenshots.cjs` na 390 i 1440 px (strona główna z serwera 127.0.0.1 na wolnym porcie): poziome
           przewijanie z `screenshots.json` i montaż obu zrzutów w jednym `zrzuty.jpg` (Pillow, a bez niego
           `screenshots.cjs --montaz`). Bez node, przeglądarki albo z --bez-zrzutow: pominięte z powodem w raporcie.
Domena: --domena, potem `domena` z `.strona.json`, potem nazwa katalogu.
Wynik w --out (domyślnie out/szybki-audyt): raport.md, audyt.json (wszystkie liczby), zrzuty/ i zrzuty.jpg.
Kod wyjścia 0, gdy raport powstał (znaleziska to nie błąd); 1 przy błędzie odczytu/zapisu, 2 przy złych argumentach.
"#;

static PUSTE: Value = Value::Null;
static META_REFRESH: LazyLock<Regex> = LazyLock::new(|| {
    let wzor = wzor_py(
        r#"<meta[^>]+http-equiv\s*=\s*["']?refresh["']?[^>]*content\s*=\s*["']?\s*\d+\s*;\s*url\s*=\s*([^"'>\s]+)"#,
    );
    RegexBuilder::new(&wzor)
        .case_insensitive(true)
        .build()
        .expect("poprawny wzór meta refresh")
});

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut wyjscie = io::stdout().lock();
    let _ = wyjscie.write_all(tekst.as_bytes());
    let _ = wyjscie.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut bledy = io::stderr().lock();
    let _ = bledy.write_all(tekst.as_bytes());
    let _ = bledy.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

fn pole<'a>(v: &'a Value, klucz: &str) -> &'a Value {
    v.get(klucz).unwrap_or(&PUSTE)
}

fn pole_map<'a>(m: &'a Map<String, Value>, klucz: &str) -> &'a Value {
    m.get(klucz).unwrap_or(&PUSTE)
}

fn lista(v: &Value) -> &[Value] {
    v.as_array().map_or(&[], Vec::as_slice)
}

fn jako_i64(v: &Value) -> i64 {
    if let Some(i) = v.as_i64() {
        i
    } else if let Some(u) = v.as_u64() {
        i64::try_from(u).unwrap_or(i64::MAX)
    } else {
        v.as_f64().map_or(0, |f| f as i64)
    }
}

fn tekst(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "None".to_owned(),
        inne => tekst_pythona(inne),
    }
}

fn tekst_pole(v: &Value, klucz: &str) -> String {
    tekst(pole(v, klucz))
}

fn prawda_pola(v: &Value, klucz: &str) -> bool {
    v.get(klucz).is_some_and(prawdziwa)
}

fn znak_statusu(status: &str) -> &'static str {
    match status {
        "ok" => "✅",
        "uwaga" => "⚠️",
        "blad" => "❌",
        _ => "",
    }
}

fn kb(n: i64) -> String {
    if n < 1024 * KB {
        format!("{} KB", (n as f64 / KB as f64).round_ties_even() as i64)
    } else {
        format!("{:.1} MB", n as f64 / KB as f64 / KB as f64).replace('.', ",")
    }
}

struct StronaSzybka {
    strona: Strona,
    skrypty: Vec<String>,
}

fn parsuj_strone(html: &str) -> StronaSzybka {
    let mut strona = Strona::default();
    let mut parser = ParserHtml::nowy();
    let mut skrypty = Vec::new();
    for zdarzenie in parser.zdarzenia(html, false) {
        match &zdarzenie {
            Zdarzenie::Start {
                tag,
                atrybuty,
                samozamykajacy,
            } => {
                let src = atrybuty
                    .iter()
                    .find(|(k, _)| k.as_str() == "src")
                    .and_then(|(_, v)| v.as_ref());
                if tag.as_str() == "script" && let Some(src) = src && !src.is_empty() {
                    skrypty.push(src.clone());
                }
                strona.handle_starttag(tag.as_str(), atrybuty);
                if *samozamykajacy {
                    strona.handle_endtag(tag.as_str());
                }
            }
            Zdarzenie::End(tag) => strona.handle_endtag(tag),
            Zdarzenie::Data(dane) => strona.handle_data(dane),
        }
    }
    StronaSzybka { strona, skrypty }
}

fn meta_tekst(strona: &Strona, key: &str, attr: &str) -> String {
    strona
        .meta_content(key, attr)
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

struct Parsery(Vec<(String, StronaSzybka)>);

impl Parsery {
    fn znajdz(&self, nazwa: &str) -> Option<&StronaSzybka> {
        self.0
            .iter()
            .find(|(n, _)| n == nazwa)
            .map(|(_, strona)| strona)
    }

    fn zawiera(&self, nazwa: &str) -> bool {
        self.0.iter().any(|(n, _)| n == nazwa)
    }
}

fn blad_seo(blad: profiles_seo_check::BladSeo) -> Blad {
    match blad {
        profiles_seo_check::BladSeo::Rdzen(b) => b,
        profiles_seo_check::BladSeo::Przerwanie(e) => Blad::bez_sciezki(e),
        profiles_seo_check::BladSeo::Python => Blad::komunikat(Rodzaj::Runtime, "błąd wywołania Pythona"),
    }
}

fn strony_i_seo(katalog: &Path) -> Result<(Value, Parsery), Blad> {
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let seo = profiles_seo_check::check_dir(katalog, None, false, &mut przerwanie).map_err(blad_seo)?;
    let strony = seo
        .get("strony")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut parsery = Vec::new();
    for s in strony {
        let plik = s.get("plik").and_then(Value::as_str).unwrap_or("").to_owned();
        let pelna = zlacz(katalog, &plik);
        let dane = przenosne::czytaj(&pelna, 10)?;
        let tekst = String::from_utf8_lossy(&dane);
        let tekst = przenosne::nowe_linie(&tekst);
        parsery.push((plik, parsuj_strone(&tekst)));
    }
    Ok((seo, Parsery(parsery)))
}

fn ocen_tytuly(parsery: &Parsery) -> Map<String, Value> {
    let mut bez_title = Vec::new();
    let mut title_dlugosc = Vec::new();
    let mut bez_description = Vec::new();
    let mut description_dlugosc = Vec::new();
    for (rel, p) in &parsery.0 {
        if rel == "404.html" {
            continue;
        }
        let title = jarvo_fundament::system::py_split(&p.strona.title)
            .collect::<Vec<_>>()
            .join(" ");
        let desc = jarvo_fundament::system::py_split(&meta_tekst(&p.strona, "description", "name"))
            .collect::<Vec<_>>()
            .join(" ");
        if title.is_empty() {
            bez_title.push(Value::String(rel.clone()));
        } else {
            let znakow = title.chars().count() as i64;
            if !(TITLE_MIN..=TITLE_MAX).contains(&znakow) {
                let mut m = Map::new();
                m.insert("plik".to_owned(), Value::String(rel.clone()));
                m.insert("znakow".to_owned(), Value::from(znakow));
                title_dlugosc.push(Value::Object(m));
            }
        }
        if desc.is_empty() {
            bez_description.push(Value::String(rel.clone()));
        } else {
            let znakow = desc.chars().count() as i64;
            if !(DESC_MIN..=DESC_MAX).contains(&znakow) {
                let mut m = Map::new();
                m.insert("plik".to_owned(), Value::String(rel.clone()));
                m.insert("znakow".to_owned(), Value::from(znakow));
                description_dlugosc.push(Value::Object(m));
            }
        }
    }
    let mut t = Map::new();
    t.insert("bez_title".to_owned(), Value::Array(bez_title));
    t.insert("title_dlugosc".to_owned(), Value::Array(title_dlugosc));
    t.insert("bez_description".to_owned(), Value::Array(bez_description));
    t.insert(
        "description_dlugosc".to_owned(),
        Value::Array(description_dlugosc),
    );
    t
}

fn ocen_naglowki(parsery: &Parsery) -> Value {
    let mut bez_h1 = Vec::new();
    let mut wiele_h1 = Vec::new();
    let mut bez_h2 = Vec::new();
    for (rel, p) in &parsery.0 {
        let h1 = p
            .strona
            .headings
            .iter()
            .filter(|(tag, _)| tag.as_str() == "h1")
            .count() as i64;
        if h1 == 0 {
            bez_h1.push(Value::String(rel.clone()));
        } else if h1 > H1_NA_STRONE {
            let mut m = Map::new();
            m.insert("plik".to_owned(), Value::String(rel.clone()));
            m.insert("h1".to_owned(), Value::from(h1));
            wiele_h1.push(Value::Object(m));
        }
        if !p.strona.headings.iter().any(|(tag, _)| tag.as_str() == "h2") {
            bez_h2.push(Value::String(rel.clone()));
        }
    }
    let mut n = Map::new();
    n.insert("bez_h1".to_owned(), Value::Array(bez_h1));
    n.insert("wiele_h1".to_owned(), Value::Array(wiele_h1));
    n.insert("bez_h2".to_owned(), Value::Array(bez_h2));
    Value::Object(n)
}

fn attr_tekst(mapa: &Map<String, Value>, klucz: &str, domyslna: &str) -> String {
    mapa.get(klucz)
        .and_then(Value::as_str)
        .map_or_else(|| domyslna.to_owned(), str::to_owned)
}

fn ocen_alt(parsery: &Parsery) -> Value {
    let mut obrazow = 0i64;
    let mut bez_alt = 0i64;
    let mut alt_todo = 0i64;
    let mut strony = Vec::new();
    for (rel, p) in &parsery.0 {
        obrazow += p.strona.imgs.len() as i64;
        let mut bez = Vec::new();
        let mut todo = Vec::new();
        for i in &p.strona.imgs {
            if !i.contains_key("alt") {
                bez.push(attr_tekst(i, "src", "?"));
            }
            let alt = i.get("alt").and_then(Value::as_str).unwrap_or("");
            if jarvo_fundament::system::py_strip(alt).to_lowercase() == "todo" {
                todo.push(attr_tekst(i, "src", "?"));
            }
        }
        bez_alt += bez.len() as i64;
        alt_todo += todo.len() as i64;
        if !bez.is_empty() || !todo.is_empty() {
            let np = bez
                .first()
                .or_else(|| todo.first())
                .cloned()
                .unwrap_or_default();
            let mut m = Map::new();
            m.insert("plik".to_owned(), Value::String(rel.clone()));
            m.insert("bez_alt".to_owned(), Value::from(bez.len() as i64));
            m.insert("alt_todo".to_owned(), Value::from(todo.len() as i64));
            m.insert("np".to_owned(), Value::String(np));
            strony.push(Value::Object(m));
        }
    }
    let mut a = Map::new();
    a.insert("obrazow".to_owned(), Value::from(obrazow));
    a.insert("bez_alt".to_owned(), Value::from(bez_alt));
    a.insert("alt_todo".to_owned(), Value::from(alt_todo));
    a.insert("strony".to_owned(), Value::Array(strony));
    Value::Object(a)
}

struct UrlCzesci {
    scheme: String,
    netloc: String,
    path: String,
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
    if let Some((przed, _)) = reszta.split_once('#') {
        reszta = przed;
    }
    if let Some((przed, _)) = reszta.split_once('?') {
        reszta = przed;
    }
    UrlCzesci {
        scheme,
        netloc,
        path: reszta.to_owned(),
    }
}

fn unquote(tekst: &str) -> String {
    if !tekst.contains('%') {
        return tekst.to_owned();
    }
    let bajty = tekst.as_bytes();
    let mut wynik = Vec::with_capacity(bajty.len());
    let mut i = 0;
    while i < bajty.len() {
        if bajty[i] == b'%' && i + 2 < bajty.len() {
            let h1 = (bajty[i + 1] as char).to_digit(16);
            let h2 = (bajty[i + 2] as char).to_digit(16);
            if let (Some(a), Some(b)) = (h1, h2) {
                wynik.push(((a << 4) | b) as u8);
                i += 3;
                continue;
            }
        }
        wynik.push(bajty[i]);
        i += 1;
    }
    String::from_utf8_lossy(&wynik).into_owned()
}

enum Cel {
    Zewnetrzny,
    Poza,
    Plik(PathBuf),
}

fn lokalny(katalog: &Path, rel: &str, href: &str, domeny: &HashSet<String>) -> Result<Cel, Blad> {
    let href = jarvo_fundament::system::py_strip(href);
    if href.is_empty() || href.starts_with('#') || href.starts_with("data:") {
        return Ok(Cel::Zewnetrzny);
    }
    let sp = urlsplit(href);
    if !sp.scheme.is_empty() && sp.scheme != "http" && sp.scheme != "https" {
        return Ok(Cel::Zewnetrzny);
    }
    if !sp.netloc.is_empty() {
        let host = sp.netloc.to_lowercase();
        let host = host.strip_prefix("www.").unwrap_or(&host);
        if !domeny.contains(host) {
            return Ok(Cel::Zewnetrzny);
        }
    }
    let sciezka = unquote(&sp.path);
    if sciezka.is_empty() {
        return Ok(Cel::Zewnetrzny);
    }
    let baza = if sciezka.starts_with('/') {
        katalog.to_path_buf()
    } else {
        rodzic_pathlib(&zlacz(katalog, rel))
    };
    let wzgledna_sciezka = sciezka.trim_start_matches('/');
    let cel = zlacz(&baza, wzgledna_sciezka);
    let cel = match jarvo_fundament::system::realpath(cel.as_os_str()) {
        Ok(real) => jarvo_fundament::system::pathlib(real.as_os_str()),
        Err(e) => return Err(Blad::bez_sciezki(e)),
    };
    let katalog_resolved = match jarvo_fundament::system::realpath(katalog.as_os_str()) {
        Ok(real) => jarvo_fundament::system::pathlib(real.as_os_str()),
        Err(e) => return Err(Blad::bez_sciezki(e)),
    };
    match wzgledna(&cel, &katalog_resolved) {
        Ok(_) => Ok(Cel::Plik(cel)),
        Err(_) => Ok(Cel::Poza),
    }
}

fn istnieje(cel: &Path, href: &str) -> bool {
    if cel.is_file() {
        return true;
    }
    if cel.is_dir() {
        for n in ["index.html", "index.php", "index.htm"] {
            if zlacz(cel, n).is_file() {
                return true;
            }
        }
    }
    let koniec = href.trim_end_matches(jarvo_fundament::system::py_isspace);
    if koniec.ends_with('/') {
        return false;
    }
    let Some(nazwa) = cel.file_name() else {
        return false;
    };
    let mut nowa = nazwa.to_os_string();
    nowa.push(".html");
    cel.with_file_name(nowa).is_file()
}

fn jako_posix_wzgledna(p: &Path) -> String {
    let tekst = tekst_sciezki(p);
    if cfg!(windows) {
        tekst.replace('\\', "/")
    } else {
        tekst
    }
}

fn obrazy_udostepniania(
    katalog: &Path,
    parsery: &Parsery,
    domeny: &HashSet<String>,
) -> Result<BTreeSet<String>, Blad> {
    let mut hrefy: Vec<(String, String)> = Vec::new();
    for (rel, p) in &parsery.0 {
        for (klucz, attr) in [
            ("og:image", "property"),
            ("twitter:image", "name"),
            ("twitter:image", "property"),
        ] {
            let href = p
                .strona
                .meta_content(klucz, attr)
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            hrefy.push((rel.clone(), href));
        }
    }
    for (rel, p) in &parsery.0 {
        for x in &p.strona.links {
            let rel_attr = x
                .get("rel")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_lowercase();
            if rel_attr.contains("icon") {
                let href = x
                    .get("href")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                hrefy.push((rel.clone(), href));
            }
        }
    }
    let katalog_resolved = match jarvo_fundament::system::realpath(katalog.as_os_str()) {
        Ok(real) => jarvo_fundament::system::pathlib(real.as_os_str()),
        Err(e) => return Err(Blad::bez_sciezki(e)),
    };
    let mut wynik = BTreeSet::new();
    for (rel, href) in hrefy {
        if let Cel::Plik(cel) = lokalny(katalog, &rel, &href, domeny)?
            && cel.is_file()
        {
            let wzgledna_sciezka = wzgledna(&cel, &katalog_resolved)?;
            wynik.insert(jako_posix_wzgledna(&wzgledna_sciezka));
        }
    }
    Ok(wynik)
}

fn rozszerzenie(rel: &str) -> String {
    let nazwa = rel.rsplit('/').next().unwrap_or(rel);
    match nazwa.rfind('.') {
        Some(i) if i > 0 && i + 1 < nazwa.len() => nazwa[i..].to_lowercase(),
        _ => String::new(),
    }
}

fn widoczne_pliki(katalog: &Path) -> Result<Vec<String>, Blad> {
    let mut wynik = Vec::new();
    widoczne_w(katalog, "", &mut wynik)?;
    Ok(wynik)
}

fn widoczne_w(katalog: &Path, rel: &str, wynik: &mut Vec<String>) -> Result<(), Blad> {
    let biezacy = if rel.is_empty() {
        katalog.to_path_buf()
    } else {
        zlacz(katalog, rel)
    };
    let Ok(wpisy) = fs::read_dir(&biezacy) else {
        return Ok(());
    };
    let mut katalogi: Vec<(String, bool)> = Vec::new();
    let mut pliki: Vec<String> = Vec::new();
    for wpis in wpisy {
        let Ok(wpis) = wpis else {
            continue;
        };
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        let pelna = wpis.path();
        let Ok(typ) = wpis.file_type() else {
            continue;
        };
        let jest_katalogiem = if typ.is_symlink() {
            fs::metadata(&pelna).map(|m| m.is_dir()).unwrap_or(false)
        } else {
            typ.is_dir()
        };
        if jest_katalogiem {
            katalogi.push((nazwa, typ.is_symlink()));
        } else {
            pliki.push(nazwa);
        }
    }
    katalogi.sort_by(|a, b| a.0.cmp(&b.0));
    pliki.sort();
    for f in pliki {
        if !f.starts_with('.') {
            let sciezka = if rel.is_empty() {
                f
            } else {
                format!("{rel}/{f}")
            };
            wynik.push(sciezka);
        }
    }
    for (nazwa, symlink) in katalogi {
        if nazwa.starts_with('.')
            || POMIJANE_KATALOGI.contains(&nazwa.as_str())
            || symlink
        {
            continue;
        }
        let nowa_rel = if rel.is_empty() {
            nazwa
        } else {
            format!("{rel}/{nazwa}")
        };
        widoczne_w(katalog, &nowa_rel, wynik)?;
    }
    Ok(())
}

fn mapa_plik_bajty(plik: &str, bajty: i64) -> Value {
    let mut m = Map::new();
    m.insert("plik".to_owned(), Value::String(plik.to_owned()));
    m.insert("bajty".to_owned(), Value::from(bajty));
    Value::Object(m)
}

fn ocen_obrazy(katalog: &Path, udostepniane: &BTreeSet<String>) -> Result<Value, Blad> {
    let mut pliki: Vec<(String, i64, String)> = Vec::new();
    for rel in widoczne_pliki(katalog)? {
        let e = rozszerzenie(&rel);
        if !OBRAZY.contains(&e.as_str()) {
            continue;
        }
        let pelna = zlacz(katalog, &rel);
        let meta = fs::metadata(&pelna).map_err(|e| Blad::systemu(e, &pelna))?;
        pliki.push((rel, meta.len() as i64, e));
    }
    pliki.sort_by_key(|p| std::cmp::Reverse(p.1));
    let liczba = pliki.len() as i64;
    let bajty: i64 = pliki.iter().map(|x| x.1).sum();
    let ponad: Vec<Value> = pliki
        .iter()
        .filter(|x| x.1 > OBRAZ_BLAD)
        .map(|x| mapa_plik_bajty(&x.0, x.1))
        .collect();
    let stare: Vec<Value> = pliki
        .iter()
        .filter(|x| {
            STARE_RASTRY.contains(&x.2.as_str())
                && x.1 > OBRAZ_STARY_UWAGA
                && !udostepniane.contains(&x.0)
        })
        .map(|x| mapa_plik_bajty(&x.0, x.1))
        .collect();
    let udostepniania: Vec<Value> = udostepniane
        .iter()
        .map(|s| Value::String(s.clone()))
        .collect();
    let najciezsze: Vec<Value> = pliki
        .iter()
        .take(5)
        .map(|x| mapa_plik_bajty(&x.0, x.1))
        .collect();
    let mut o = Map::new();
    o.insert("liczba".to_owned(), Value::from(liczba));
    o.insert("bajty".to_owned(), Value::from(bajty));
    o.insert("ponad_300kb".to_owned(), Value::Array(ponad));
    o.insert(
        "stary_format_ponad_100kb".to_owned(),
        Value::Array(stare),
    );
    o.insert("udostepniania_i_ikony".to_owned(), Value::Array(udostepniania));
    o.insert("najciezsze".to_owned(), Value::Array(najciezsze));
    Ok(Value::Object(o))
}

fn ma_scheme(s: &str) -> bool {
    s.find(':')
        .is_some_and(|i| i > 0 && s[..i].chars().all(|c| c.is_ascii_alphabetic()))
}

fn posix_normpath(s: &str) -> String {
    if s.is_empty() {
        return ".".to_owned();
    }
    let absolutny = s.starts_with('/');
    let mut czesci: Vec<&str> = Vec::new();
    for c in s.split('/') {
        if c.is_empty() || c == "." {
            continue;
        }
        if c == ".." {
            if (!absolutny && czesci.is_empty()) || czesci.last() == Some(&"..") {
                czesci.push(c);
            } else if !czesci.is_empty() {
                czesci.pop();
            }
        } else {
            czesci.push(c);
        }
    }
    let mut wynik = if absolutny { "/".to_owned() } else { String::new() };
    wynik.push_str(&czesci.join("/"));
    if wynik.is_empty() { ".".to_owned() } else { wynik }
}

fn strona_glowna(katalog: &Path, parsery: &Parsery) -> Result<Option<String>, Blad> {
    if parsery.zawiera("index.html") {
        return Ok(Some("index.html".to_owned()));
    }
    let korzen = zlacz(katalog, "index.html");
    if korzen.is_file() {
        let dane = przenosne::czytaj(&korzen, 10)?;
        let tekst = String::from_utf8_lossy(&dane);
        let tekst = przenosne::nowe_linie(&tekst);
        let przyciety: String = tekst.chars().take(20000).collect();
        if let Some(caps) = META_REFRESH.captures(&przyciety) {
            let grupa = caps.get(1).map_or("", |m| m.as_str());
            let cel = grupa.split('#').next().unwrap_or("");
            let cel = cel.split('?').next().unwrap_or("");
            if !ma_scheme(cel) {
                let baza = if cel.starts_with('/') {
                    cel.trim_start_matches('/').to_owned()
                } else {
                    cel.trim_start_matches(['.', '/']).to_owned()
                };
                let rel = posix_normpath(&baza);
                let rel = rel.trim_start_matches('/');
                for kandydat in [
                    format!("{rel}/index.html"),
                    rel.to_owned(),
                    format!("{rel}.html"),
                ] {
                    if parsery.zawiera(&kandydat) {
                        return Ok(Some(kandydat));
                    }
                }
            }
        }
    }
    for k in ["pl/index.html", "en/index.html"] {
        if parsery.zawiera(k) {
            return Ok(Some(k.to_owned()));
        }
    }
    Ok(None)
}

fn ocen_glowna(
    katalog: &Path,
    parsery: &Parsery,
    domeny: &HashSet<String>,
) -> Result<Option<Value>, Blad> {
    let Some(plik) = strona_glowna(katalog, parsery)? else {
        return Ok(None);
    };
    let Some(p) = parsery.znajdz(&plik) else {
        return Ok(None);
    };
    let mut css = Vec::new();
    for x in &p.strona.links {
        let rel_attr = x
            .get("rel")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_lowercase();
        if rel_attr.contains("stylesheet") {
            css.push(
                x.get("href")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
            );
        }
    }
    let js = p.skrypty.clone();
    let obrazy: Vec<String> = p
        .strona
        .imgs
        .iter()
        .map(|i| {
            i.get("src")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned()
        })
        .collect();
    let zasoby = [("css", css), ("js", js), ("obrazy", obrazy)];
    let plik_pelny = zlacz(katalog, &plik);
    let html = fs::metadata(&plik_pelny)
        .map_err(|e| Blad::systemu(e, &plik_pelny))?
        .len() as i64;
    let mut w = Map::new();
    w.insert("plik".to_owned(), Value::String(plik.clone()));
    w.insert("html".to_owned(), Value::from(html));
    w.insert("css".to_owned(), Value::from(0i64));
    w.insert("js".to_owned(), Value::from(0i64));
    w.insert("obrazy".to_owned(), Value::from(0i64));
    w.insert("zewnetrzne".to_owned(), Value::from(0i64));
    let mut widziane: HashSet<PathBuf> = HashSet::new();
    for (typ, hrefy) in zasoby {
        for href in hrefy {
            match lokalny(katalog, &plik, &href, domeny)? {
                Cel::Zewnetrzny => {
                    if !jarvo_fundament::system::py_strip(&href).is_empty() && !href.starts_with("data:") {
                        let stara = w.get("zewnetrzne").and_then(Value::as_i64).unwrap_or(0);
                        w.insert("zewnetrzne".to_owned(), Value::from(stara + 1));
                    }
                }
                Cel::Plik(cel) => {
                    if cel.is_file() && !widziane.contains(&cel) {
                        widziane.insert(cel.clone());
                        let rozmiar = fs::metadata(&cel)
                            .map_err(|e| Blad::systemu(e, &cel))?
                            .len() as i64;
                        let stara = w.get(typ).and_then(Value::as_i64).unwrap_or(0);
                        w.insert(typ.to_owned(), Value::from(stara + rozmiar));
                    }
                }
                Cel::Poza => {}
            }
        }
    }
    let razem = ["html", "css", "js", "obrazy"]
        .iter()
        .map(|k| w.get(*k).and_then(Value::as_i64).unwrap_or(0))
        .sum::<i64>();
    w.insert("razem".to_owned(), Value::from(razem));
    Ok(Some(Value::Object(w)))
}

fn ocen_linki(
    katalog: &Path,
    parsery: &Parsery,
    domeny: &HashSet<String>,
) -> Result<Value, Blad> {
    let mut martwe = Vec::new();
    let mut sprawdzone = 0i64;
    for (rel, p) in &parsery.0 {
        let mut widziane = HashSet::new();
        for href in &p.strona.anchors {
            if !widziane.insert(href.clone()) {
                continue;
            }
            match lokalny(katalog, rel, href, domeny)? {
                Cel::Zewnetrzny => continue,
                Cel::Poza => {
                    sprawdzone += 1;
                    let mut m = Map::new();
                    m.insert("plik".to_owned(), Value::String(rel.clone()));
                    m.insert("href".to_owned(), Value::String(href.clone()));
                    martwe.push(Value::Object(m));
                }
                Cel::Plik(cel) => {
                    sprawdzone += 1;
                    if !istnieje(&cel, href) {
                        let mut m = Map::new();
                        m.insert("plik".to_owned(), Value::String(rel.clone()));
                        m.insert("href".to_owned(), Value::String(href.clone()));
                        martwe.push(Value::Object(m));
                    }
                }
            }
        }
    }
    let mut l = Map::new();
    l.insert("sprawdzone".to_owned(), Value::from(sprawdzone));
    l.insert("martwe".to_owned(), Value::Array(martwe));
    Ok(Value::Object(l))
}

fn ocen_indeksowanie(seo: &Value) -> Value {
    let witryna = pole(seo, "witryna");
    let bledy_witryny = lista(pole(witryna, "errors"));
    let brak_robots = bledy_witryny
        .iter()
        .any(|m| m.as_str().is_some_and(|s| s.contains("brak robots.txt")));
    let brak_sitemap = bledy_witryny
        .iter()
        .any(|m| m.as_str().is_some_and(|s| s.contains("brak sitemap")));
    let mut bez_canonical = Vec::new();
    let mut zly_canonical = Vec::new();
    let mut bez_lang = Vec::new();
    let mut bez_viewport = Vec::new();
    let mut noindex = Vec::new();
    for s in lista(pole(seo, "strony")) {
        let plik = s.get("plik").and_then(Value::as_str).unwrap_or("").to_owned();
        let bledy = lista(pole(pole(s, "head"), "errors"));
        for m in bledy {
            let tekst = m.as_str().unwrap_or("");
            if tekst.starts_with("brak link rel=canonical") {
                bez_canonical.push(Value::String(plik.clone()));
            } else if tekst.starts_with("canonical") {
                zly_canonical.push(Value::String(plik.clone()));
            } else if tekst.starts_with("brak atrybutu lang") {
                bez_lang.push(Value::String(plik.clone()));
            } else if tekst.starts_with("brak meta viewport") {
                bez_viewport.push(Value::String(plik.clone()));
            } else if tekst.contains("noindex") {
                noindex.push(Value::String(plik.clone()));
            }
        }
    }
    let mut i = Map::new();
    i.insert("brak_robots".to_owned(), Value::Bool(brak_robots));
    i.insert("brak_sitemap".to_owned(), Value::Bool(brak_sitemap));
    i.insert("bez_canonical".to_owned(), Value::Array(bez_canonical));
    i.insert("zly_canonical".to_owned(), Value::Array(zly_canonical));
    i.insert("bez_lang".to_owned(), Value::Array(bez_lang));
    i.insert("bez_viewport".to_owned(), Value::Array(bez_viewport));
    i.insert("noindex".to_owned(), Value::Array(noindex));
    Value::Object(i)
}

fn ocen_og(seo: &Value) -> Value {
    let mut strony = Vec::new();
    for s in lista(pole(seo, "strony")) {
        let plik = s.get("plik").and_then(Value::as_str).unwrap_or("");
        let bledy = lista(pole(pole(s, "og"), "errors"));
        if !bledy.is_empty() && plik != "404.html" {
            let mut m = Map::new();
            m.insert("plik".to_owned(), Value::String(plik.to_owned()));
            m.insert("braki".to_owned(), Value::Array(bledy.to_vec()));
            strony.push(Value::Object(m));
        }
    }
    let np: Vec<Value> = strony.iter().take(3).cloned().collect();
    let mut o = Map::new();
    o.insert(
        "strony_z_bledami".to_owned(),
        Value::from(strony.len() as i64),
    );
    o.insert("np".to_owned(), Value::Array(np));
    Value::Object(o)
}

struct SerwerStatyczny {
    port: u16,
    stop: Arc<AtomicBool>,
    watek: Option<std::thread::JoinHandle<()>>,
}

impl SerwerStatyczny {
    fn nowy(katalog: &Path) -> io::Result<Self> {
        let gniazdo = TcpListener::bind(("127.0.0.1", 0))?;
        gniazdo.set_nonblocking(true)?;
        let port = gniazdo.local_addr()?.port();
        let katalog = katalog.to_path_buf();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_watek = Arc::clone(&stop);
        let watek = std::thread::spawn(move || {
            while !stop_watek.load(Ordering::SeqCst) {
                match gniazdo.accept() {
                    Ok((strumien, _)) => {
                        let katalog = katalog.clone();
                        let _ = std::thread::spawn(move || {
                            let _ = obsluz_polaczenie(strumien, &katalog);
                        });
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        });
        Ok(Self {
            port,
            stop,
            watek: Some(watek),
        })
    }
}

impl Drop for SerwerStatyczny {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(watek) = self.watek.take() {
            let _ = watek.join();
        }
    }
}

fn typ_zawartosci(p: &Path) -> &'static str {
    let rozszerzenie = p
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match rozszerzenie.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "otf" => "font/otf",
        "wasm" => "application/wasm",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

fn odpowiedz(
    strumien: &mut TcpStream,
    status: &str,
    typ: &str,
    tresc: &[u8],
    bez_tresci: bool,
) -> io::Result<()> {
    let naglowki = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {typ}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        tresc.len()
    );
    strumien.write_all(naglowki.as_bytes())?;
    if !bez_tresci {
        strumien.write_all(tresc)?;
    }
    strumien.flush()
}

fn obsluz_polaczenie(mut strumien: TcpStream, katalog: &Path) -> io::Result<()> {
    let _ = strumien.set_read_timeout(Some(Duration::from_secs(10)));
    let _ = strumien.set_write_timeout(Some(Duration::from_secs(10)));
    let mut bufor = [0u8; 8192];
    let mut dane = Vec::new();
    loop {
        let n = strumien.read(&mut bufor)?;
        if n == 0 {
            break;
        }
        dane.extend_from_slice(&bufor[..n]);
        if dane.windows(4).any(|w| w == &b"\r\n\r\n"[..]) || dane.len() > 65536 {
            break;
        }
    }
    let tekst = String::from_utf8_lossy(&dane);
    let pierwsza = tekst.lines().next().unwrap_or("");
    let mut czesci = pierwsza.split_whitespace();
    let metoda = czesci.next().unwrap_or("");
    let sciezka = czesci.next().unwrap_or("/");
    if metoda != "GET" && metoda != "HEAD" {
        return odpowiedz(
            &mut strumien,
            "405 Method Not Allowed",
            "text/plain; charset=utf-8",
            b"",
            metoda == "HEAD",
        );
    }
    let bez = sciezka.split(['?', '#']).next().unwrap_or("/");
    let bez = unquote(bez);
    let mut plik = katalog.to_path_buf();
    let mut ok = true;
    for czesc in bez.split('/') {
        if czesc.is_empty() || czesc == "." {
            continue;
        }
        if czesc == ".." || czesc.contains('\\') || czesc.contains('\0') {
            ok = false;
            break;
        }
        plik.push(czesc);
    }
    if !ok {
        return odpowiedz(
            &mut strumien,
            "404 Not Found",
            "text/html; charset=utf-8",
            b"",
            metoda == "HEAD",
        );
    }
    let plik = if plik.is_dir() {
        let i1 = plik.join("index.html");
        if i1.is_file() {
            i1
        } else {
            let i2 = plik.join("index.htm");
            if i2.is_file() { i2 } else { plik }
        }
    } else {
        plik
    };
    match fs::read(&plik) {
        Ok(tresc) => odpowiedz(
            &mut strumien,
            "200 OK",
            typ_zawartosci(&plik),
            &tresc,
            metoda == "HEAD",
        ),
        Err(_) => odpowiedz(
            &mut strumien,
            "404 Not Found",
            "text/html; charset=utf-8",
            b"",
            metoda == "HEAD",
        ),
    }
}

fn zrzuty(katalog: &Path, out: &Path) -> Result<Value, Blad> {
    let Some(node) = jarvo_fundament::system::ktory(OsStr::new("node"), None) else {
        let mut m = Map::new();
        m.insert(
            "pominiete".to_owned(),
            Value::String(
                "brak node w PATH (zrzuty i przewijanie w bok nie sprawdzone)".to_owned(),
            ),
        );
        return Ok(Value::Object(m));
    };
    let node = node.to_string_lossy().into_owned();
    let Some(chrome) = chrome_path() else {
        let mut m = Map::new();
        m.insert("pominiete".to_owned(), Value::String(brak_chrome()));
        return Ok(Value::Object(m));
    };
    let katalog_zrzutow = zlacz(out, "zrzuty");
    let serwer = match SerwerStatyczny::nowy(katalog) {
        Ok(s) => s,
        Err(e) => return Err(Blad::systemu(e, Path::new("127.0.0.1"))),
    };
    let here = katalog_skryptow_web();
    let mut cmd = Command::new(&node);
    cmd.arg(tekst_sciezki(&zlacz(&here, "screenshots.cjs")))
        .arg(format!("http://127.0.0.1:{}/", serwer.port))
        .arg(tekst_sciezki(&katalog_zrzutow))
        .arg("--widths")
        .arg(format!("{SZER_TELEFON},{SZER_KOMPUTER}"))
        .arg("--montaz")
        .arg(tekst_sciezki(&zlacz(out, "zrzuty.jpg")))
        .arg("--montaz-szer")
        .arg(MONTAZ_SZER.to_string());
    cmd.env("CHROME_PATH", &chrome);
    let wynik = proces::proba(&mut cmd, Duration::from_secs_f64(ZRZUTY_LIMIT_S as f64));
    drop(serwer);
    let output = match wynik {
        Ok(Some(o)) => o,
        Ok(None) => {
            let mut m = Map::new();
            m.insert(
                "pominiete".to_owned(),
                Value::String(format!("przeglądarka nie skończyła w {ZRZUTY_LIMIT_S} s")),
            );
            return Ok(Value::Object(m));
        }
        Err(e) => return Err(Blad::systemu(e, Path::new(&node))),
    };
    let kod = proces::kod(output.status);
    if kod != 0 {
        let stderr = proces::tekst(&output.stderr);
        let przyciety = jarvo_fundament::system::py_strip(&stderr);
        let linie = jarvo_fundament::tekst::linie(przyciety);
        let pierwsza = linie.first().copied().unwrap_or("bez komunikatu");
        let pierwsza: String = pierwsza.chars().take(200).collect();
        let mut m = Map::new();
        m.insert(
            "pominiete".to_owned(),
            Value::String(format!("przeglądarka niedostępna ({pierwsza})")),
        );
        return Ok(Value::Object(m));
    }
    let plik_dane = zlacz(&katalog_zrzutow, "screenshots.json");
    let dane = przenosne::czytaj(&plik_dane, 10)?;
    let dane = parsuj_json_bajtow(&dane)?;
    let Some(dane_obj) = dane.as_object() else {
        return Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(&dane)),
        ));
    };
    let results_val = dane_obj
        .get("results")
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let Some(results) = results_val.as_array() else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(&results_val)),
        ));
    };
    let mut szerokosci = Map::new();
    let mut pliki = Vec::new();
    for x in results {
        let Some(x_obj) = x.as_object() else {
            return Err(Blad::komunikat(Rodzaj::ZlyTyp, "obiekt wyniku"));
        };
        let plik_val = x_obj
            .get("file")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "file"))?;
        let plik_str = plik_val
            .as_str()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "expected str"))?;
        let plik = jarvo_fundament::system::pathlib(OsStr::new(plik_str));
        let rel = match wzgledna(&plik, out) {
            Ok(w) => jako_posix_wzgledna(&w),
            Err(_) => jarvo_fundament::system::nazwa(&plik)
                .to_string_lossy()
                .into_owned(),
        };
        pliki.push(Value::String(rel));
        let width_val = x_obj
            .get("width")
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "width"))?;
        let klucz = tekst_pythona(&width_val);
        let mut wpis = Map::new();
        wpis.insert(
            "status_http".to_owned(),
            x_obj.get("status").cloned().unwrap_or(Value::Null),
        );
        wpis.insert(
            "przewijanie_w_bok".to_owned(),
            Value::Bool(prawda_pola(x, "horizontal_scroll")),
        );
        wpis.insert(
            "szerokosc_tresci".to_owned(),
            x_obj.get("scroll_width").cloned().unwrap_or(Value::Null),
        );
        let wystajace = match x_obj.get("overflowing_elements") {
            Some(v) if prawdziwa(v) => v.clone(),
            _ => Value::Array(Vec::new()),
        };
        wpis.insert("wystajace".to_owned(), wystajace);
        szerokosci.insert(klucz, Value::Object(wpis));
    }
    let mut wynik = Map::new();
    wynik.insert("szerokosci".to_owned(), Value::Object(szerokosci));
    wynik.insert("pliki".to_owned(), Value::Array(pliki));
    let montaz = if zlacz(out, "zrzuty.jpg").is_file() {
        Value::String("zrzuty.jpg".to_owned())
    } else {
        Value::Null
    };
    let brak_montazu = montaz.is_null();
    wynik.insert("montaz".to_owned(), montaz);
    if brak_montazu {
        wynik.insert(
            "montaz_brak".to_owned(),
            Value::String(
                "montaż nie powstał (ani Pillow, ani --montaz screenshots.cjs)".to_owned(),
            ),
        );
    }
    Ok(Value::Object(wynik))
}

fn gdzie(lista: &[Value], co: &str) -> String {
    let x = &lista[0];
    let opis = match x {
        Value::Object(mapa) => mapa.get("plik").map_or_else(|| "None".to_owned(), tekst),
        inne => tekst(inne),
    };
    format!("{co}: {}, np. {opis}", lista.len())
}

fn dodaj_wiersz(w: &mut Vec<Value>, nazwa: &str, status: &str, opis: String) {
    let mut m = Map::new();
    m.insert("obszar".to_owned(), Value::String(nazwa.to_owned()));
    m.insert("status".to_owned(), Value::String(status.to_owned()));
    m.insert("opis".to_owned(), Value::String(opis));
    w.push(Value::Object(m));
}

fn dodaj_poprawke(p: &mut Vec<(i64, String)>, waga: i64, tekst: String) {
    p.push((waga, tekst));
}

fn wiersze_i_poprawki(a: &Map<String, Value>) -> (Vec<Value>, Vec<Value>) {
    let mut w: Vec<Value> = Vec::new();
    let mut p: Vec<(i64, String)> = Vec::new();
    let n = jako_i64(pole_map(a, "strony"));

    let t = pole_map(a, "tytuly");
    let bez_title = lista(pole(t, "bez_title"));
    let bez_description = lista(pole(t, "bez_description"));
    let title_dlugosc = lista(pole(t, "title_dlugosc"));
    let description_dlugosc = lista(pole(t, "description_dlugosc"));
    let duplikaty = lista(pole(t, "duplikaty"));
    let mut czesci: Vec<String> = Vec::new();
    if !bez_title.is_empty() {
        czesci.push(format!("bez title ({})", gdzie(bez_title, "stron")));
        dodaj_poprawke(
            &mut p,
            88,
            format!(
                "Dodaj `<title>` ({TITLE_MIN}–{TITLE_MAX} znaków) ({}).",
                gdzie(bez_title, "stron")
            ),
        );
    }
    if !bez_description.is_empty() {
        czesci.push(format!(
            "bez description ({})",
            gdzie(bez_description, "stron")
        ));
        dodaj_poprawke(
            &mut p,
            70,
            format!(
                "Dopisz meta description ({DESC_MIN}–{DESC_MAX} znaków, zachęta do kliknięcia) ({}).",
                gdzie(bez_description, "stron")
            ),
        );
    }
    for (klucz, nazwa, od, do_) in [
        ("title_dlugosc", "title", TITLE_MIN, TITLE_MAX),
        ("description_dlugosc", "description", DESC_MIN, DESC_MAX),
    ] {
        let wartosci = lista(pole(t, klucz));
        if let Some(x) = wartosci.first() {
            czesci.push(format!(
                "{nazwa} poza {od}–{do_} znaków (stron: {}, np. {}: {})",
                wartosci.len(),
                tekst_pole(x, "plik"),
                tekst_pole(x, "znakow")
            ));
        }
    }
    let dl_len = title_dlugosc.len() + description_dlugosc.len();
    if dl_len > 0 {
        let mut pliki_dl: BTreeSet<String> = BTreeSet::new();
        for x in title_dlugosc.iter().chain(description_dlugosc.iter()) {
            if let Some(plik) = x.get("plik").and_then(Value::as_str) {
                pliki_dl.insert(plik.to_owned());
            }
        }
        let pierwszy = title_dlugosc
            .first()
            .or_else(|| description_dlugosc.first())
            .expect("niepusta lista");
        dodaj_poprawke(
            &mut p,
            35,
            format!(
                "Dopasuj długość: title {TITLE_MIN}–{TITLE_MAX}, description {DESC_MIN}–{DESC_MAX} znaków (stron: {}, np. {}: {} znaków).",
                pliki_dl.len(),
                tekst_pole(pierwszy, "plik"),
                tekst_pole(pierwszy, "znakow")
            ),
        );
    }
    if !duplikaty.is_empty() {
        czesci.push(format!(
            "powtórzone między stronami: {}",
            duplikaty.len()
        ));
        let skroc: String = tekst(&duplikaty[0]).chars().take(90).collect();
        dodaj_poprawke(
            &mut p,
            40,
            format!("Nadaj każdej stronie własny title i description ({skroc})."),
        );
    }
    let status = if !bez_title.is_empty() || !bez_description.is_empty() {
        "blad"
    } else if dl_len > 0 || !duplikaty.is_empty() {
        "uwaga"
    } else {
        "ok"
    };
    let opis = if czesci.is_empty() {
        format!("w normie na wszystkich stronach ({n})")
    } else {
        czesci.join("; ")
    };
    dodaj_wiersz(&mut w, "Title i description", status, opis);

    let h = pole_map(a, "naglowki");
    let bez_h1 = lista(pole(h, "bez_h1"));
    let wiele_h1 = lista(pole(h, "wiele_h1"));
    let bez_h2 = lista(pole(h, "bez_h2"));
    let mut czesci: Vec<String> = Vec::new();
    if !bez_h1.is_empty() {
        czesci.push(format!("bez H1 ({})", gdzie(bez_h1, "stron")));
        dodaj_poprawke(
            &mut p,
            65,
            format!(
                "Dodaj jeden H1 z głównym tematem strony ({}).",
                gdzie(bez_h1, "stron")
            ),
        );
    }
    if let Some(x) = wiele_h1.first() {
        let plik = tekst_pole(x, "plik");
        let h1 = tekst_pole(x, "h1");
        czesci.push(format!(
            "więcej niż jeden H1 (stron: {}, np. {plik}: {h1})",
            wiele_h1.len()
        ));
        dodaj_poprawke(
            &mut p,
            50,
            format!(
                "Zostaw jeden H1 na stronie, pozostałe zamień na H2 (stron: {}, np. {plik}: H1 × {h1}).",
                wiele_h1.len()
            ),
        );
    }
    czesci.push(format!("bez H2: {}/{}", bez_h2.len(), n));
    let status = if !bez_h1.is_empty() {
        "blad"
    } else if !wiele_h1.is_empty() {
        "uwaga"
    } else {
        "ok"
    };
    dodaj_wiersz(&mut w, "Nagłówki H1/H2", status, czesci.join("; "));

    let al = pole_map(a, "alt");
    let bez_alt = jako_i64(pole(al, "bez_alt"));
    let alt_todo = jako_i64(pole(al, "alt_todo"));
    let obrazow = jako_i64(pole(al, "obrazow"));
    let strony_alt = lista(pole(al, "strony"));
    if bez_alt != 0 || alt_todo != 0 {
        let x = &strony_alt[0];
        let plik = tekst_pole(x, "plik");
        let np = tekst_pole(x, "np");
        dodaj_wiersz(
            &mut w,
            "Alt w obrazkach",
            "blad",
            format!(
                "bez alt: {bez_alt}, alt=\"TODO\": {alt_todo} z {obrazow} (stron: {}, np. {plik}: {np})",
                strony_alt.len()
            ),
        );
        dodaj_poprawke(
            &mut p,
            60,
            format!(
                "Opisz obrazy w `alt` (obrazów: {}, np. {plik}: {np}); ozdobniki: `alt=\"\"`.",
                bez_alt + alt_todo
            ),
        );
    } else {
        dodaj_wiersz(
            &mut w,
            "Alt w obrazkach",
            "ok",
            format!("obrazów w `<img>`: {obrazow}, wszystkie z alt"),
        );
    }

    let o = pole_map(a, "obrazy");
    let liczba = jako_i64(pole(o, "liczba"));
    let bajty = jako_i64(pole(o, "bajty"));
    let ponad = lista(pole(o, "ponad_300kb"));
    let stare = lista(pole(o, "stary_format_ponad_100kb"));
    let najciezsze = lista(pole(o, "najciezsze"));
    let mut opis = format!(
        "plików: {liczba}, razem {}; > 300 KB: {}; JPEG/PNG > 100 KB: {}",
        kb(bajty),
        ponad.len(),
        stare.len()
    );
    if let Some(x) = najciezsze.first() {
        opis.push_str(&format!(
            "; najcięższy {} ({})",
            tekst_pole(x, "plik"),
            kb(jako_i64(pole(x, "bajty")))
        ));
    }
    let status = if !ponad.is_empty() {
        "blad"
    } else if !stare.is_empty() {
        "uwaga"
    } else {
        "ok"
    };
    dodaj_wiersz(&mut w, "Obrazy (waga i format)", status, opis);
    if let Some(x) = ponad.first() {
        dodaj_poprawke(
            &mut p,
            75,
            format!(
                "Zmniejsz obrazy > 300 KB do szerokości wyświetlania i skompresuj (zdjęcia WebP/AVIF, obraz OG JPEG), skill `optymalizacja-obrazow` (plików: {}, np. {}: {}).",
                ponad.len(),
                tekst_pole(x, "plik"),
                kb(jako_i64(pole(x, "bajty")))
            ),
        );
    } else if let Some(x) = stare.first() {
        dodaj_poprawke(
            &mut p,
            45,
            format!(
                "Zamień JPEG/PNG > 100 KB na WebP/AVIF (plików: {}, np. {}: {}).",
                stare.len(),
                tekst_pole(x, "plik"),
                kb(jako_i64(pole(x, "bajty")))
            ),
        );
    }

    let g = pole_map(a, "waga_glownej");
    if g.is_null() {
        dodaj_wiersz(
            &mut w,
            "Waga strony głównej",
            "uwaga",
            "nie znalazłem strony głównej (index.html ani pl/, en/)".to_owned(),
        );
    } else {
        let razem = jako_i64(pole(g, "razem"));
        let html = jako_i64(pole(g, "html"));
        let css = jako_i64(pole(g, "css"));
        let js = jako_i64(pole(g, "js"));
        let obrazy = jako_i64(pole(g, "obrazy"));
        let zewnetrzne = jako_i64(pole(g, "zewnetrzne"));
        let mut opis = format!(
            "{}: HTML {}, CSS {}, JS {}, obrazy {}",
            kb(razem),
            kb(html),
            kb(css),
            kb(js),
            kb(obrazy)
        );
        if zewnetrzne != 0 {
            opis.push_str(&format!(
                "; zasoby z innych domen (niewliczone): {zewnetrzne}"
            ));
        }
        let status = if razem > GLOWNA_BLAD {
            "blad"
        } else if razem > GLOWNA_UWAGA {
            "uwaga"
        } else {
            "ok"
        };
        dodaj_wiersz(&mut w, "Waga strony głównej", status, opis);
        if status != "ok" {
            let mut najw = "css";
            let mut najw_wart = css;
            for (k, wart) in [("js", js), ("obrazy", obrazy)] {
                if wart > najw_wart {
                    najw = k;
                    najw_wart = wart;
                }
            }
            let nazwa_najw = if najw == "obrazy" {
                "obrazy".to_owned()
            } else {
                najw.to_uppercase()
            };
            dodaj_poprawke(
                &mut p,
                if status == "blad" { 85 } else { 55 },
                format!(
                    "Odchudź stronę główną ({}: {}, cel < 1 MB); najwięcej ważą {nazwa_najw}: {}.",
                    tekst_pole(g, "plik"),
                    kb(razem),
                    kb(najw_wart)
                ),
            );
        }
    }

    let z = pole_map(a, "responsywnosc");
    if z.get("pominiete").is_some() {
        dodaj_wiersz(
            &mut w,
            "Telefon i komputer (przewijanie w bok)",
            "uwaga",
            format!("nie sprawdzone, zrzuty pominięte: {}", tekst_pole(z, "pominiete")),
        );
    } else {
        let szerokosci = pole(z, "szerokosci");
        let tel = szerokosci.get("390").unwrap_or(&PUSTE);
        let kom = szerokosci.get("1440").unwrap_or(&PUSTE);
        let mut czesci: Vec<String> = Vec::new();
        for (szer, x) in [(SZER_TELEFON, tel), (SZER_KOMPUTER, kom)] {
            if prawda_pola(x, "przewijanie_w_bok") {
                let tresc = tekst_pole(x, "szerokosc_tresci");
                let wystajace = lista(pole(x, "wystajace"));
                let dopisek = if let Some(e) = wystajace.first() {
                    format!(", np. `{}`", tekst(e))
                } else {
                    String::new()
                };
                czesci.push(format!(
                    "{szer} px: przewija się w bok (treść {tresc} px{dopisek})"
                ));
            } else {
                czesci.push(format!("{szer} px: bez przewijania w bok"));
            }
        }
        let status = if prawda_pola(tel, "przewijanie_w_bok") {
            "blad"
        } else if prawda_pola(kom, "przewijanie_w_bok") {
            "uwaga"
        } else {
            "ok"
        };
        dodaj_wiersz(
            &mut w,
            "Telefon i komputer (przewijanie w bok)",
            status,
            czesci.join("; "),
        );
        for (szer, x, waga) in [(SZER_TELEFON, tel, 100), (SZER_KOMPUTER, kom, 55)] {
            if prawda_pola(x, "przewijanie_w_bok") {
                let tresc = tekst_pole(x, "szerokosc_tresci");
                let wystajace = lista(pole(x, "wystajace"));
                let pierwsze: Vec<String> = wystajace
                    .iter()
                    .take(3)
                    .map(|e| format!("`{}`", tekst(e)))
                    .collect();
                let wystaje = if pierwsze.is_empty() {
                    "element szerszy niż ekran".to_owned()
                } else {
                    pierwsze.join(", ")
                };
                dodaj_poprawke(
                    &mut p,
                    waga,
                    format!(
                        "Usuń przewijanie w bok na {szer} px (index.html, treść {tresc} px): wystaje {wystaje}; `max-width: 100%`, zawijanie długich słów."
                    ),
                );
            }
        }
    }

    let i = pole_map(a, "indeksowanie");
    let mut braki: Vec<&str> = Vec::new();
    if prawda_pola(i, "brak_robots") {
        braki.push("robots.txt");
    }
    if prawda_pola(i, "brak_sitemap") {
        braki.push("sitemap");
    }
    let mut czesci: Vec<String> = Vec::new();
    if !braki.is_empty() {
        czesci.push(format!("brak {}", braki.join(" i ")));
    }
    for (klucz, etykieta) in [
        ("noindex", "noindex"),
        ("bez_viewport", "bez viewport"),
        ("bez_lang", "bez lang"),
        ("bez_canonical", "bez canonical"),
        ("zly_canonical", "zły canonical"),
    ] {
        let wartosci = lista(pole(i, klucz));
        if !wartosci.is_empty() {
            czesci.push(format!("{etykieta} ({})", gdzie(wartosci, "stron")));
        }
    }
    let glowna = match pole_map(a, "waga_glownej") {
        Value::Object(mapa) => mapa
            .get("plik")
            .and_then(Value::as_str)
            .map_or_else(|| "index.html".to_owned(), str::to_owned),
        _ => "index.html".to_owned(),
    };
    let noindex_lista = lista(pole(i, "noindex"));
    let glowna_noindex = noindex_lista
        .iter()
        .any(|x| x.as_str() == Some(glowna.as_str()));
    let bez_viewport = lista(pole(i, "bez_viewport"));
    let status = if glowna_noindex || !bez_viewport.is_empty() {
        "blad"
    } else if !czesci.is_empty() {
        "uwaga"
    } else {
        "ok"
    };
    dodaj_wiersz(
        &mut w,
        "Indeksowanie (robots.txt, sitemap, canonical, lang, viewport)",
        status,
        if czesci.is_empty() {
            "robots.txt, sitemap, canonical, lang i viewport w porządku".to_owned()
        } else {
            czesci.join("; ")
        },
    );
    if glowna_noindex {
        dodaj_poprawke(
            &mut p,
            95,
            format!("Usuń `noindex` ze strony głównej ({glowna}): Google jej nie pokaże."),
        );
    } else if !noindex_lista.is_empty() {
        dodaj_poprawke(
            &mut p,
            20,
            format!(
                "Sprawdź, czy `noindex` jest celowy ({}): te strony nie trafią do Google.",
                gdzie(noindex_lista, "stron")
            ),
        );
    }
    if !bez_viewport.is_empty() {
        dodaj_poprawke(
            &mut p,
            90,
            format!(
                "Dodaj `<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">` ({}).",
                gdzie(bez_viewport, "stron")
            ),
        );
    }
    if !braki.is_empty() {
        dodaj_poprawke(
            &mut p,
            40,
            format!(
                "Dodaj {} w katalogu głównym (sitemap z adresami wszystkich stron: {n}).",
                braki.join(" i ")
            ),
        );
    }
    let bez_lang = lista(pole(i, "bez_lang"));
    let bez_canonical = lista(pole(i, "bez_canonical"));
    let zly_canonical = lista(pole(i, "zly_canonical"));
    if !bez_lang.is_empty() || !bez_canonical.is_empty() || !zly_canonical.is_empty() {
        let mut zle_set: BTreeSet<String> = BTreeSet::new();
        for l in [bez_lang, bez_canonical, zly_canonical] {
            for x in l {
                if let Some(s) = x.as_str() {
                    zle_set.insert(s.to_owned());
                }
            }
        }
        let zle: Vec<Value> = zle_set.into_iter().map(Value::String).collect();
        let mut co: Vec<&str> = Vec::new();
        if !bez_lang.is_empty() {
            co.push("`<html lang=\"pl\">`");
        }
        if !bez_canonical.is_empty() || !zly_canonical.is_empty() {
            co.push("bezwzględny `<link rel=\"canonical\">` na adres tej strony");
        }
        dodaj_poprawke(
            &mut p,
            30,
            format!("Uzupełnij {} ({}).", co.join(" i "), gdzie(&zle, "stron")),
        );
    }

    let og = pole_map(a, "udostepnianie");
    let strony_z_bledami = jako_i64(pole(og, "strony_z_bledami"));
    if strony_z_bledami != 0 {
        let np = lista(pole(og, "np"));
        let x = &np[0];
        let plik = tekst_pole(x, "plik");
        let braki_og = lista(pole(x, "braki"));
        let braki_skroc: Vec<String> = braki_og.iter().take(3).map(tekst).collect();
        dodaj_wiersz(
            &mut w,
            "Udostępnianie (Open Graph)",
            "uwaga",
            format!(
                "stron z brakami: {strony_z_bledami}/{n} (np. {plik}: {})",
                braki_skroc.join(", ")
            ),
        );
        dodaj_poprawke(
            &mut p,
            25,
            format!(
                "Dodaj og:title, og:image (1200×630) i twitter:card dla podglądu linku w Messengerze i na Facebooku (stron: {strony_z_bledami}, np. {plik})."
            ),
        );
    } else {
        dodaj_wiersz(
            &mut w,
            "Udostępnianie (Open Graph)",
            "ok",
            "og:title, og:image i twitter:card na każdej stronie".to_owned(),
        );
    }

    let li = pole_map(a, "linki");
    let martwe = lista(pole(li, "martwe"));
    let sprawdzone = jako_i64(pole(li, "sprawdzone"));
    if let Some(x) = martwe.first() {
        let plik = tekst_pole(x, "plik");
        let href = tekst_pole(x, "href");
        dodaj_wiersz(
            &mut w,
            "Linki wewnętrzne",
            "blad",
            format!(
                "martwe: {} z {sprawdzone} (np. {plik} → {href})",
                martwe.len()
            ),
        );
        dodaj_poprawke(
            &mut p,
            80,
            format!(
                "Popraw albo usuń martwe linki wewnętrzne (linków: {}, np. {plik} → `{href}`).",
                martwe.len()
            ),
        );
    } else {
        dodaj_wiersz(
            &mut w,
            "Linki wewnętrzne",
            "ok",
            format!("sprawdzonych: {sprawdzone}, wszystkie prowadzą do plików"),
        );
    }

    p.sort_by_key(|x| std::cmp::Reverse(x.0));
    let poprawki: Vec<Value> = p
        .into_iter()
        .take(POPRAWEK)
        .map(|(waga, tekst)| {
            let mut m = Map::new();
            m.insert("waga".to_owned(), Value::from(waga));
            m.insert("tekst".to_owned(), Value::String(tekst));
            Value::Object(m)
        })
        .collect();
    (w, poprawki)
}

fn raport_md(a: &Value) -> String {
    let czas_s = pole(a, "czas_s").as_f64().unwrap_or(0.0);
    let czas = format!("{czas_s:.1}").replace('.', ",");
    let mut linie: Vec<String> = Vec::new();
    linie.push(format!("# Szybki audyt: {}", tekst_pole(a, "domena")));
    linie.push(String::new());
    linie.push(format!(
        "Data: {} · stron: {} · czas skryptu: {czas} s",
        tekst_pole(a, "data"),
        tekst_pole(a, "strony")
    ));
    linie.push(String::new());
    linie.push("| Obszar | Wynik | Szczegóły |".to_owned());
    linie.push("|---|---|---|".to_owned());
    for w in lista(pole(a, "wiersze")) {
        let obszar = tekst_pole(w, "obszar");
        let status = tekst_pole(w, "status");
        let opis = tekst_pole(w, "opis").replace('|', "/");
        linie.push(format!(
            "| {obszar} | {} | {opis} |",
            znak_statusu(&status)
        ));
    }
    linie.push(String::new());
    linie.push(format!("## {POPRAWEK} najważniejszych poprawek"));
    linie.push(String::new());
    let poprawki = lista(pole(a, "poprawki"));
    if poprawki.is_empty() {
        linie.push("Brak poprawek z podstawowej listy.".to_owned());
    } else {
        for (k, x) in poprawki.iter().enumerate() {
            linie.push(format!("{}. {}", k + 1, tekst_pole(x, "tekst")));
        }
    }
    let z = pole(a, "responsywnosc");
    linie.push(String::new());
    if z.get("pominiete").is_some() {
        linie.push(format!(
            "Zrzuty pominięte: {}.",
            tekst_pole(z, "pominiete")
        ));
    } else {
        let pliki: Vec<String> = lista(pole(z, "pliki")).iter().map(tekst).collect();
        let montaz = pole(z, "montaz");
        if prawdziwa(montaz) {
            linie.push(format!(
                "Zrzuty: {}, montaż {}.",
                pliki.join(", "),
                tekst(montaz)
            ));
        } else {
            linie.push(format!(
                "Zrzuty: {}; {}.",
                pliki.join(", "),
                tekst_pole(z, "montaz_brak")
            ));
        }
    }
    linie.join("\n") + "\n"
}

fn domena_z_json(v: Option<&Value>) -> Result<Option<String>, Blad> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) if s.is_empty() => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(inne) if !prawdziwa(inne) => Ok(None),
        Some(inne) => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'lower'", typ_pythona(inne)),
        )),
    }
}

fn audyt(
    katalog: &Path,
    out: &Path,
    domena: Option<String>,
    bez_zrzutow: bool,
) -> Result<Value, Blad> {
    let t0 = Instant::now();
    let mut domena = domena.filter(|s| !s.is_empty());
    if domena.is_none() {
        let plik = zlacz(katalog, ".strona.json");
        if let Ok(dane) = fs::read(&plik)
            && let Ok(wartosc) = parsuj_json_bajtow(&dane)
            && let Value::Object(mapa) = &wartosc
        {
            domena = domena_z_json(mapa.get("domena"))?;
        }
    }
    let domena = match domena {
        Some(d) => d,
        None => {
            let resolved = jarvo_fundament::system::realpath(katalog.as_os_str())
                .map_err(Blad::bez_sciezki)?;
            jarvo_fundament::system::nazwa(&resolved)
                .to_string_lossy()
                .into_owned()
        }
    };
    let domena = domena.to_lowercase();
    let domena = domena.strip_prefix("www.").unwrap_or(&domena).to_owned();
    let (seo, parsery) = strony_i_seo(katalog)?;
    let mut domeny = HashSet::new();
    domeny.insert(domena.clone());
    let mut tytuly = ocen_tytuly(&parsery);
    let duplikaty: Vec<Value> = lista(pole(pole(&seo, "witryna"), "errors"))
        .iter()
        .filter(|m| {
            m.as_str().is_some_and(|s| {
                s.starts_with("ten sam title") || s.starts_with("ten sam description")
            })
        })
        .cloned()
        .collect();
    tytuly.insert("duplikaty".to_owned(), Value::Array(duplikaty));

    let mut a = Map::new();
    a.insert("domena".to_owned(), Value::String(domena));
    a.insert(
        "data".to_owned(),
        Value::String(Local::now().date_naive().format("%Y-%m-%d").to_string()),
    );
    a.insert("strony".to_owned(), Value::from(parsery.0.len() as i64));
    let mut progi = Map::new();
    progi.insert(
        "title".to_owned(),
        Value::Array(vec![Value::from(TITLE_MIN), Value::from(TITLE_MAX)]),
    );
    progi.insert(
        "description".to_owned(),
        Value::Array(vec![Value::from(DESC_MIN), Value::from(DESC_MAX)]),
    );
    progi.insert("h1_na_strone".to_owned(), Value::from(H1_NA_STRONE));
    progi.insert("obraz_blad_b".to_owned(), Value::from(OBRAZ_BLAD));
    progi.insert(
        "obraz_stary_format_uwaga_b".to_owned(),
        Value::from(OBRAZ_STARY_UWAGA),
    );
    progi.insert("glowna_uwaga_b".to_owned(), Value::from(GLOWNA_UWAGA));
    progi.insert("glowna_blad_b".to_owned(), Value::from(GLOWNA_BLAD));
    progi.insert(
        "szerokosci".to_owned(),
        Value::Array(vec![
            Value::from(SZER_TELEFON),
            Value::from(SZER_KOMPUTER),
        ]),
    );
    a.insert("progi".to_owned(), Value::Object(progi));
    a.insert("tytuly".to_owned(), Value::Object(tytuly));
    a.insert("naglowki".to_owned(), ocen_naglowki(&parsery));
    a.insert("alt".to_owned(), ocen_alt(&parsery));
    let udostepniane = obrazy_udostepniania(katalog, &parsery, &domeny)?;
    a.insert(
        "obrazy".to_owned(),
        ocen_obrazy(katalog, &udostepniane)?,
    );
    a.insert(
        "waga_glownej".to_owned(),
        ocen_glowna(katalog, &parsery, &domeny)?.unwrap_or(Value::Null),
    );
    a.insert("indeksowanie".to_owned(), ocen_indeksowanie(&seo));
    a.insert("udostepnianie".to_owned(), ocen_og(&seo));
    a.insert("linki".to_owned(), ocen_linki(katalog, &parsery, &domeny)?);
    let responsywnosc = if bez_zrzutow {
        let mut m = Map::new();
        m.insert(
            "pominiete".to_owned(),
            Value::String("uruchomione z --bez-zrzutow".to_owned()),
        );
        Value::Object(m)
    } else {
        zrzuty(katalog, out)?
    };
    a.insert("responsywnosc".to_owned(), responsywnosc);
    let mut seo_check = Map::new();
    seo_check.insert(
        "summary".to_owned(),
        seo.get("summary").cloned().unwrap_or(Value::Null),
    );
    seo_check.insert(
        "witryna".to_owned(),
        seo.get("witryna").cloned().unwrap_or(Value::Null),
    );
    a.insert("seo_check".to_owned(), Value::Object(seo_check));
    let (wiersze, poprawki) = wiersze_i_poprawki(&a);
    a.insert("wiersze".to_owned(), Value::Array(wiersze));
    a.insert("poprawki".to_owned(), Value::Array(poprawki));
    let czas = zaokraglij(t0.elapsed().as_secs_f64(), 1);
    a.insert(
        "czas_s".to_owned(),
        Value::Number(serde_json::Number::from_f64(czas).unwrap_or(serde_json::Number::from(0i64))),
    );
    Ok(Value::Object(a))
}

fn akcja_pomocy() -> Value {
    json!({
        "flagi": ["-h", "--help"],
        "dest": "help",
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": "show this help message and exit",
        "dzieci": [],
        "akcja": "_HelpAction",
        "typ": "str",
        "domyslna": "==SUPPRESS=="
    })
}

fn akcja_pozycyjna() -> Value {
    json!({
        "flagi": [],
        "dest": "katalog",
        "nargs": null,
        "metavar": null,
        "wybory": null,
        "wymagane": true,
        "pomoc": "lokalna kopia strony (public_html, dist)",
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": "str",
        "domyslna": null
    })
}

fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    nargs: Option<&str>,
    wymagane: bool,
    akcja: &str,
    domyslna: Value,
    pomoc: Option<&str>,
) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": nargs,
        "metavar": null,
        "wybory": null,
        "wymagane": wymagane,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": akcja,
        "typ": "str",
        "domyslna": domyslna
    })
}

fn schemat_argumentow() -> Value {
    let opcje = vec![
        akcja_pomocy(),
        akcja_opcji(
            &["--out"],
            "out",
            None,
            false,
            "_StoreAction",
            Value::String("out/szybki-audyt".to_owned()),
            Some("katalog wyniku (domyślnie out/szybki-audyt)"),
        ),
        akcja_opcji(
            &["--domena"],
            "domena",
            None,
            false,
            "_StoreAction",
            Value::Null,
            Some("domena strony (domyślnie z .strona.json)"),
        ),
        akcja_opcji(
            &["--bez-zrzutow"],
            "bez_zrzutow",
            Some("0"),
            false,
            "_StoreTrueAction",
            Value::Bool(false),
            Some("bez przeglądarki: zrzuty i przewijanie pominięte"),
        ),
        akcja_opcji(
            &["--json"],
            "json",
            Some("0"),
            false,
            "_StoreTrueAction",
            Value::Bool(false),
            Some("audyt.json na stdout zamiast podsumowania"),
        ),
    ];
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "szybki_audyt.py",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {"tytul": "positional arguments", "akcje": [akcja_pozycyjna()]},
            {"tytul": "options", "akcje": opcje}
        ]
    })
}

/// Uruchamia `szybki_audyt.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    utf8();
    let schemat = schemat_argumentow();
    let pola = match parsuj_skrypt(&schemat, argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let katalog_arg = pola.get("katalog").and_then(Value::as_str).unwrap_or("");
    let katalog = jarvo_fundament::system::pathlib(OsStr::new(katalog_arg));
    if !katalog.is_dir() {
        wypisz_stderr(&format!(
            "Błąd: {} nie jest katalogiem\n",
            tekst_sciezki(&katalog)
        ));
        return 1;
    }
    let out_arg = pola
        .get("out")
        .and_then(Value::as_str)
        .unwrap_or("out/szybki-audyt");
    let out = jarvo_fundament::system::pathlib(OsStr::new(out_arg));
    let domena = pola
        .get("domena")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let bez_zrzutow = pola
        .get("bez_zrzutow")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let json_flag = pola.get("json").and_then(Value::as_bool).unwrap_or(false);
    let wynik = (|| -> Result<Value, Blad> {
        fs::create_dir_all(&out).map_err(|e| Blad::systemu(e, &out))?;
        let a = audyt(&katalog, &out, domena, bez_zrzutow)?;
        let tekst_json = dumps(&a, false, false, Some(1));
        profiles_mobile_lib::zapisz(&zlacz(&out, "audyt.json"), &tekst_json)?;
        let raport = raport_md(&a);
        profiles_mobile_lib::zapisz(&zlacz(&out, "raport.md"), &raport)?;
        Ok(a)
    })();
    let a = match wynik {
        Ok(a) => a,
        Err(blad) => {
            if matches!(&blad, Blad::System { .. }) {
                wypisz_stderr(&format!("Błąd odczytu/zapisu: {blad}\n"));
            } else {
                wypisz_blad(&blad);
            }
            return 1;
        }
    };
    if json_flag {
        wypisz_stdout(&format!("{}\n", dumps(&a, false, false, Some(1))));
    } else {
        let mut tekst = String::new();
        for w in lista(pole(&a, "wiersze")) {
            let status = tekst_pole(w, "status");
            let obszar = tekst_pole(w, "obszar");
            let opis = tekst_pole(w, "opis");
            tekst.push_str(&format!(
                "{} {obszar}: {opis}\n",
                znak_statusu(&status)
            ));
        }
        let czas = pole(&a, "czas_s").as_f64().unwrap_or(0.0);
        tekst.push_str(&format!(
            "Raport: {} · czas: {} s\n",
            tekst_sciezki(&zlacz(&out, "raport.md")),
            repr_float(czas)
        ));
        wypisz_stdout(&tekst);
    }
    0
}
