//! `jarvo skrypt stock`: darmowe ujęcia i zdjęcia (Pexels, Pixabay) oraz dźwięki (Openverse/Freesound): szukanie, arkusze, pobieranie.

use std::collections::HashSet;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::{Duration, UNIX_EPOCH};

use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::json as fjson;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;

use crate::bledy::{BladSkryptu, wypisz_blad};
use crate::edytor::{self, py_float_str, zaokraglij};
use crate::inspiracje::blad_transportu_urllib;
use crate::wideo_lib as wl;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/stock.json")).expect("schemat stock.json"));

const UA: &str = "Jarvo-Wideograf/1.0 (+https://github.com/)";
const LICENSES: [(&str, &str); 2] = [
    (
        "pexels",
        "Licencja Pexels: darmowe użycie komercyjne, bez wymogu podpisu (mile widziany); nie sprzedawać bez zmian, \
         nie sugerować poparcia osób z kadru. https://www.pexels.com/license/",
    ),
    (
        "pixabay",
        "Licencja Pixabay (Content License): darmowe użycie komercyjne, bez wymogu podpisu; nie sprzedawać \
         ani nie rozpowszechniać samego pliku, rozpoznawalne znaki towarowe nie w reklamie towarów i usług, \
         rozpoznawalne osoby nie w złym świetle. https://pixabay.com/service/license-summary/",
    ),
];
const OPENVERSE: &str = "https://api.openverse.org/v1";
const OV_ZRODLA: &str = "freesound";
const OV_LICENCJE: [(&str, &str); 2] = [("cc0", "cc0,pdm"), ("by", "cc0,pdm,by")];
const OV_NA_STRONIE: [(&str, &str); 3] = [
    ("cc0", "creativecommons.org/publicdomain/zero/1.0"),
    ("pdm", "creativecommons.org/publicdomain/mark/1.0"),
    ("by", "creativecommons.org/licenses/by/{wersja}"),
];
const OV_NAZWY: [(&str, &str); 3] = [
    ("cc0", "CC0 1.0 (domena publiczna): bez podpisu, także komercyjnie"),
    (
        "pdm",
        "Public Domain Mark (domena publiczna): bez podpisu, także komercyjnie",
    ),
    (
        "by",
        "CC BY {wersja}: także komercyjnie, podpis autora obowiązkowy (opis posta albo RAPORT/napisy końcowe)",
    ),
];
const RODZAJE: [(&str, f64, f64); 3] = [("efekt", 0.05, 15.0), ("tlo", 10.0, 600.0), ("muzyka", 20.0, 600.0)];

#[derive(Debug)]
enum BladStock {
    Stock(String),
    Inny(BladSkryptu),
}

impl From<BladSkryptu> for BladStock {
    fn from(b: BladSkryptu) -> Self {
        BladStock::Inny(b)
    }
}

impl From<jarvo_fundament::blad::Blad> for BladStock {
    fn from(b: jarvo_fundament::blad::Blad) -> Self {
        BladStock::Inny(BladSkryptu::from(b))
    }
}

impl From<std::io::Error> for BladStock {
    fn from(e: std::io::Error) -> Self {
        BladStock::Inny(BladSkryptu::from(jarvo_fundament::blad::Blad::bez_sciezki(e)))
    }
}

fn stock(msg: impl Into<String>) -> BladStock {
    BladStock::Stock(msg.into())
}

type Wynik<T> = Result<T, BladStock>;

fn num(x: f64) -> Value {
    Number::from_f64(x).map(Value::Number).unwrap_or(Value::Null)
}

pub(crate) fn prawda(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(o)) => !o.is_empty(),
    }
}

fn wart(v: &Value, klucz: &str) -> Value {
    v.get(klucz).cloned().unwrap_or(Value::Null)
}

fn py_str(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        inne => fjson::tekst_pythona(inne),
    }
}

fn quote_py(s: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '~' | '/') {
            out.push(c);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn quote_plus_py(s: &str) -> String {
    let mut out = String::new();
    for &b in s.as_bytes() {
        let c = b as char;
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '~') {
            out.push(c);
        } else if c == ' ' {
            out.push('+');
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn netloc(url: &str) -> String {
    let po = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    po.split(['/', '?', '#']).next().unwrap_or("").to_owned()
}

pub(crate) fn mtime_s(p: &Path) -> Option<f64> {
    fs::metadata(p)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_secs_f64())
}

fn agent_z_timeout(sek: u64) -> ureq::Agent {
    let czas = Duration::from_secs(sek);
    ureq::AgentBuilder::new()
        .timeout_connect(czas)
        .timeout_read(czas)
        .timeout_write(czas)
        .build()
}

fn get_bytes(url: &str, headers: &[(&str, &str)], timeout: u64) -> Wynik<Vec<u8>> {
    let agent = agent_z_timeout(timeout);
    let mut req = agent.get(url).set("User-Agent", UA);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    match req.call() {
        Ok(odp) => {
            let mut reader = odp.into_reader();
            let mut dane = Vec::new();
            reader
                .read_to_end(&mut dane)
                .map_err(|e| BladStock::Inny(BladSkryptu::from(jarvo_fundament::blad::Blad::bez_sciezki(e))))?;
            Ok(dane)
        }
        Err(ureq::Error::Status(kod, _)) => {
            let host = netloc(url);
            if kod == 401 || kod == 403 {
                Err(stock(format!("{host}: klucz API odrzucony ({kod})")))
            } else if kod == 429 {
                Err(stock(format!("{host}: limit zapytań (429), spróbuj za chwilę")))
            } else {
                let bez = url.split('?').next().unwrap_or(url);
                Err(stock(format!("{bez}: HTTP {kod}")))
            }
        }
        Err(ureq::Error::Transport(t)) => {
            let powod = blad_transportu_urllib(&t);
            Err(stock(format!("{}: brak połączenia ({powod})", netloc(url))))
        }
    }
}

fn json_z(url: &str, headers: &[(&str, &str)]) -> Wynik<Value> {
    let katalog = wl::cache_dir(&["stock", "zapytania"])?;
    let skrot = wl::digest(&[Value::String(url.to_owned())]);
    let cache = katalog.join(format!("{skrot}.json"));
    let teraz = edytor::czas_teraz();
    if cache.exists() && mtime_s(&cache).is_some_and(|m| m > teraz - 24.0 * 3600.0) {
        let tekst = przenosne::czytaj_tekst(&cache, Kodowanie::Utf8, 10)?;
        let data = parsuj_json(&tekst)?;
        return Ok(data);
    }
    let bajty = get_bytes(url, headers, 30)?;
    let tekst = String::from_utf8_lossy(&bajty).into_owned();
    let data = parsuj_json(&tekst)?;
    let zapis = fjson::dumps(&data, true, false, None);
    edytor::zapisz_atomowo(&cache, &zapis)?;
    Ok(data)
}

fn keys() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (p, v) in [("pexels", "PEXELS_API_KEY"), ("pixabay", "PIXABAY_API_KEY")] {
        if let Ok(s) = std::env::var(v) {
            let s = s.trim().to_owned();
            if !s.is_empty() {
                out.push((p.to_owned(), s));
            }
        }
    }
    out
}

fn orientacja(fmt: &str) -> Wynik<String> {
    wl::orientation(fmt)
        .map(|s| s.to_owned())
        .map_err(|e| BladStock::Inny(BladSkryptu::from(e)))
}

fn pixabay_orient(fmt: &str) -> Wynik<String> {
    let o = orientacja(fmt)?;
    Ok(match o.as_str() {
        "portrait" => "vertical".to_owned(),
        "landscape" => "horizontal".to_owned(),
        _ => "all".to_owned(),
    })
}

fn search_pexels(key: &str, query: &str, kind: &str, fmt: &str, n: i64) -> Wynik<Vec<Value>> {
    let q = quote_py(query);
    let naglowki = [("Authorization", key)];
    if kind == "wideo" {
        let url = format!(
            "https://api.pexels.com/videos/search?query={q}&orientation={}&per_page={}&locale=pl-PL",
            orientacja(fmt)?,
            (n * 2).min(40)
        );
        let data = json_z(&url, &naglowki)?;
        let mut out = Vec::new();
        if let Some(videos) = data.get("videos").and_then(Value::as_array) {
            for v in videos {
                let mut files = Vec::new();
                if let Some(vf) = v.get("video_files").and_then(Value::as_array) {
                    for f in vf {
                        if prawda(f.get("link")) && prawda(f.get("width")) && prawda(f.get("height")) {
                            let mut m = Map::new();
                            m.insert("url".to_owned(), wart(f, "link"));
                            m.insert("szer".to_owned(), wart(f, "width"));
                            m.insert("wys".to_owned(), wart(f, "height"));
                            m.insert("fps".to_owned(), wart(f, "fps"));
                            files.push(Value::Object(m));
                        }
                    }
                }
                let user = v.get("user").cloned().unwrap_or(Value::Null);
                let mut m = Map::new();
                m.insert(
                    "id".to_owned(),
                    Value::String(format!("pexels:{}", py_str(v.get("id").unwrap_or(&Value::Null)))),
                );
                m.insert("zrodlo".to_owned(), Value::String("pexels".to_owned()));
                m.insert("typ".to_owned(), Value::String("wideo".to_owned()));
                m.insert("szer".to_owned(), wart(v, "width"));
                m.insert("wys".to_owned(), wart(v, "height"));
                m.insert("sek".to_owned(), wart(v, "duration"));
                m.insert("podglad".to_owned(), wart(v, "image"));
                m.insert("strona".to_owned(), wart(v, "url"));
                m.insert("autor".to_owned(), wart(&user, "name"));
                m.insert("autor_url".to_owned(), wart(&user, "url"));
                m.insert("pliki".to_owned(), Value::Array(files));
                out.push(Value::Object(m));
            }
        }
        return Ok(out);
    }
    let url = format!(
        "https://api.pexels.com/v1/search?query={q}&orientation={}&per_page={}&locale=pl-PL",
        orientacja(fmt)?,
        (n * 2).min(40)
    );
    let data = json_z(&url, &naglowki)?;
    let mut out = Vec::new();
    if let Some(photos) = data.get("photos").and_then(Value::as_array) {
        for p in photos {
            let src = p.get("src").cloned().unwrap_or(Value::Null);
            let mut plik = Map::new();
            plik.insert("url".to_owned(), wart(&src, "original"));
            plik.insert("szer".to_owned(), wart(p, "width"));
            plik.insert("wys".to_owned(), wart(p, "height"));
            let mut m = Map::new();
            m.insert(
                "id".to_owned(),
                Value::String(format!("pexels:{}", py_str(p.get("id").unwrap_or(&Value::Null)))),
            );
            m.insert("zrodlo".to_owned(), Value::String("pexels".to_owned()));
            m.insert("typ".to_owned(), Value::String("zdjecie".to_owned()));
            m.insert("szer".to_owned(), wart(p, "width"));
            m.insert("wys".to_owned(), wart(p, "height"));
            m.insert("podglad".to_owned(), wart(&src, "medium"));
            m.insert("strona".to_owned(), wart(p, "url"));
            m.insert("autor".to_owned(), wart(p, "photographer"));
            m.insert("autor_url".to_owned(), wart(p, "photographer_url"));
            m.insert("alt".to_owned(), wart(p, "alt"));
            m.insert("pliki".to_owned(), Value::Array(vec![Value::Object(plik)]));
            out.push(Value::Object(m));
        }
    }
    Ok(out)
}

fn search_pixabay(key: &str, query: &str, kind: &str, fmt: &str, n: i64) -> Wynik<Vec<Value>> {
    let q = quote_py(query);
    let per = (n * 2).clamp(3, 50);
    if kind == "wideo" {
        let url = format!("https://pixabay.com/api/videos/?key={key}&q={q}&per_page={per}&lang=pl&safesearch=true");
        let data = json_z(&url, &[])?;
        let mut out = Vec::new();
        if let Some(hits) = data.get("hits").and_then(Value::as_array) {
            for h in hits {
                let vids = h.get("videos").and_then(Value::as_object);
                let mut files: Vec<Value> = Vec::new();
                let mut big: Option<(i64, Value)> = None;
                let mut thumb: Option<Value> = None;
                if let Some(v) = vids {
                    for f in v.values() {
                        if prawda(f.get("url")) && prawda(f.get("width")) {
                            let szer = f.get("width").and_then(Value::as_i64).unwrap_or(0);
                            let wys = f.get("height").and_then(Value::as_i64).unwrap_or(0);
                            let mut m = Map::new();
                            m.insert("url".to_owned(), wart(f, "url"));
                            m.insert("szer".to_owned(), wart(f, "width"));
                            m.insert("wys".to_owned(), wart(f, "height"));
                            files.push(Value::Object(m.clone()));
                            let pow = szer.saturating_mul(wys);
                            if big.as_ref().is_none_or(|(b, _)| pow > *b) {
                                big = Some((pow, Value::Object(m)));
                            }
                        }
                    }
                    for k in ["medium", "small", "large"] {
                        if let Some(f) = v.get(k)
                            && prawda(f.get("thumbnail"))
                        {
                            thumb = Some(wart(f, "thumbnail"));
                            break;
                        }
                    }
                }
                let big_v = big.map(|(_, v)| v).unwrap_or_else(|| Value::Object(Map::new()));
                let mut m = Map::new();
                m.insert(
                    "id".to_owned(),
                    Value::String(format!("pixabay:{}", py_str(h.get("id").unwrap_or(&Value::Null)))),
                );
                m.insert("zrodlo".to_owned(), Value::String("pixabay".to_owned()));
                m.insert("typ".to_owned(), Value::String("wideo".to_owned()));
                m.insert("szer".to_owned(), wart(&big_v, "szer"));
                m.insert("wys".to_owned(), wart(&big_v, "wys"));
                m.insert("sek".to_owned(), wart(h, "duration"));
                m.insert("podglad".to_owned(), thumb.unwrap_or(Value::Null));
                m.insert("strona".to_owned(), wart(h, "pageURL"));
                m.insert("autor".to_owned(), wart(h, "user"));
                m.insert(
                    "autor_url".to_owned(),
                    Value::String(format!(
                        "https://pixabay.com/users/{}-{}/",
                        py_str(h.get("user").unwrap_or(&Value::Null)),
                        py_str(h.get("user_id").unwrap_or(&Value::Null))
                    )),
                );
                m.insert("tagi".to_owned(), wart(h, "tags"));
                m.insert("pliki".to_owned(), Value::Array(files));
                out.push(Value::Object(m));
            }
        }
        return Ok(out);
    }
    let url = format!(
        "https://pixabay.com/api/?key={key}&q={q}&image_type=photo&orientation={}&per_page={per}&lang=pl&safesearch=true",
        pixabay_orient(fmt)?
    );
    let data = json_z(&url, &[])?;
    let mut out = Vec::new();
    if let Some(hits) = data.get("hits").and_then(Value::as_array) {
        for h in hits {
            let mut plik = Map::new();
            plik.insert("url".to_owned(), wart(h, "largeImageURL"));
            plik.insert("szer".to_owned(), wart(h, "imageWidth"));
            plik.insert("wys".to_owned(), wart(h, "imageHeight"));
            let mut m = Map::new();
            m.insert(
                "id".to_owned(),
                Value::String(format!("pixabay:{}", py_str(h.get("id").unwrap_or(&Value::Null)))),
            );
            m.insert("zrodlo".to_owned(), Value::String("pixabay".to_owned()));
            m.insert("typ".to_owned(), Value::String("zdjecie".to_owned()));
            m.insert("szer".to_owned(), wart(h, "imageWidth"));
            m.insert("wys".to_owned(), wart(h, "imageHeight"));
            m.insert("podglad".to_owned(), wart(h, "webformatURL"));
            m.insert("strona".to_owned(), wart(h, "pageURL"));
            m.insert("autor".to_owned(), wart(h, "user"));
            m.insert("tagi".to_owned(), wart(h, "tags"));
            m.insert("pliki".to_owned(), Value::Array(vec![Value::Object(plik)]));
            out.push(Value::Object(m));
        }
    }
    Ok(out)
}

fn search_provider(prov: &str, key: &str, query: &str, kind: &str, fmt: &str, n: i64) -> Wynik<Vec<Value>> {
    match prov {
        "pexels" => search_pexels(key, query, kind, fmt, n),
        "pixabay" => search_pixabay(key, query, kind, fmt, n),
        _ => Ok(Vec::new()),
    }
}

fn ov_licencja(klucz: &str) -> &'static str {
    OV_LICENCJE
        .iter()
        .find(|(k, _)| *k == klucz)
        .map(|(_, v)| *v)
        .unwrap_or("cc0,pdm")
}

fn ov_na_stronie(kod: &str) -> Option<&'static str> {
    OV_NA_STRONIE.iter().find(|(k, _)| *k == kod).map(|(_, v)| *v)
}

fn ov_nazwa(kod: &str) -> &'static str {
    OV_NAZWY.iter().find(|(k, _)| *k == kod).map(|(_, v)| *v).unwrap_or("")
}

/// Nagłówki z odpowiedzi z tokenem aplikacji; token trafia do `plik`, żeby starczył do końca swojej ważności.
fn ov_token(json: &Value, cid: String, plik: &Path, teraz: f64) -> Vec<(String, String)> {
    let token = json.get("access_token").and_then(Value::as_str).unwrap_or("");
    if token.is_empty() {
        eprintln!("ℹ Openverse: odpowiedź bez tokenu aplikacji, szukam bez klucza.");
        return Vec::new();
    }
    let wygasa = json.get("expires_in").and_then(Value::as_f64).unwrap_or(3600.0);
    let mut m = Map::new();
    m.insert("id".to_owned(), Value::String(cid));
    m.insert("token".to_owned(), Value::String(token.to_owned()));
    m.insert("do".to_owned(), num(teraz + wygasa));
    let tekst = fjson::dumps(&Value::Object(m), true, false, None);
    // Nowy plik z prawami 0600 od początku; na Windows dostęp tylko dla właściciela ustawia druga funkcja.
    if przenosne::zapisz_atomowo(plik, tekst.as_bytes(), Some(0o600), 10).is_ok() {
        let _ = wl::tylko_dla_wlasciciela(plik);
    }
    vec![("Authorization".to_owned(), format!("Bearer {token}"))]
}

fn ov_naglowki() -> Wynik<Vec<(String, String)>> {
    let cid = std::env::var("OPENVERSE_CLIENT_ID")
        .unwrap_or_default()
        .trim()
        .to_owned();
    let sec = std::env::var("OPENVERSE_CLIENT_SECRET")
        .unwrap_or_default()
        .trim()
        .to_owned();
    if cid.is_empty() || sec.is_empty() {
        return Ok(Vec::new());
    }
    let katalog = wl::cache_dir(&["stock"])?;
    let plik = katalog.join("openverse-token.json");
    let teraz = edytor::czas_teraz();
    if let Ok(tekst) = fs::read_to_string(&plik)
        && let Ok(t) = parsuj_json(&tekst)
    {
        let id = t.get("id").and_then(Value::as_str).unwrap_or("");
        let do_czas = t.get("do").and_then(Value::as_f64).unwrap_or(0.0);
        if id == cid.as_str()
            && do_czas > teraz + 60.0
            && let Some(token) = t.get("token").and_then(Value::as_str).filter(|x| !x.is_empty())
        {
            return Ok(vec![("Authorization".to_owned(), format!("Bearer {token}"))]);
        }
    }
    let dane = format!(
        "grant_type=client_credentials&client_id={}&client_secret={}",
        quote_plus_py(&cid),
        quote_plus_py(&sec)
    );
    let agent = agent_z_timeout(30);
    let odp = agent
        .post(&format!("{OPENVERSE}/auth_tokens/token/"))
        .set("User-Agent", UA)
        .set("Content-Type", "application/x-www-form-urlencoded")
        .send_bytes(dane.as_bytes());
    match odp {
        Ok(r) => {
            let mut reader = r.into_reader();
            let mut bajty = Vec::new();
            if reader.read_to_end(&mut bajty).is_err() {
                eprintln!("ℹ Openverse: token aplikacji nieudany (błąd odczytu), szukam bez klucza.");
                return Ok(Vec::new());
            }
            let tekst = String::from_utf8_lossy(&bajty).into_owned();
            let json = match parsuj_json(&tekst) {
                Ok(v) => v,
                Err(e) => {
                    eprintln!("ℹ Openverse: token aplikacji nieudany ({e}), szukam bez klucza.");
                    return Ok(Vec::new());
                }
            };
            Ok(ov_token(&json, cid, &plik, teraz))
        }
        Err(e) => {
            let opis = match e {
                ureq::Error::Status(kod, _) => format!("HTTP Error {kod}"),
                ureq::Error::Transport(t) => format!("<urlopen error {}>", blad_transportu_urllib(&t)),
            };
            eprintln!("ℹ Openverse: token aplikacji nieudany ({opis}), szukam bez klucza.");
            Ok(Vec::new())
        }
    }
}

fn ov_json(url: &str) -> Wynik<Value> {
    let naglowki = ov_naglowki()?;
    let pary: Vec<(&str, &str)> = naglowki.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    match json_z(url, &pary) {
        Ok(v) => Ok(v),
        Err(BladStock::Stock(msg)) if msg.contains("429") => Err(stock(
            "Openverse: limit zapytań bez klucza (20 na minutę, 200 na dzień). Spróbuj później albo dodaj \
             OPENVERSE_CLIENT_ID i OPENVERSE_CLIENT_SECRET (bezpłatna rejestracja aplikacji).",
        )),
        Err(inne) => Err(inne),
    }
}

fn ov_item(r: &Value) -> Value {
    let lic = r.get("license").and_then(Value::as_str).unwrap_or("").to_lowercase();
    let wer = wart(r, "license_version");
    let dur = r.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    let mut tagi = Vec::new();
    if let Some(tags) = r.get("tags").and_then(Value::as_array) {
        for t in tags {
            if prawda(t.get("name")) {
                tagi.push(wart(t, "name"));
                if tagi.len() >= 8 {
                    break;
                }
            }
        }
    }
    let mut plik = Map::new();
    plik.insert("url".to_owned(), wart(r, "url"));
    let mut m = Map::new();
    m.insert(
        "id".to_owned(),
        Value::String(format!("openverse:{}", py_str(r.get("id").unwrap_or(&Value::Null)))),
    );
    m.insert("zrodlo".to_owned(), Value::String("openverse".to_owned()));
    m.insert("typ".to_owned(), Value::String("dzwiek".to_owned()));
    m.insert("tytul".to_owned(), wart(r, "title"));
    m.insert("sek".to_owned(), num(zaokraglij(dur / 1000.0, 2)));
    m.insert("licencja_kod".to_owned(), Value::String(lic));
    m.insert("licencja_wersja".to_owned(), wer);
    m.insert("licencja_url".to_owned(), wart(r, "license_url"));
    m.insert("atrybucja".to_owned(), wart(r, "attribution"));
    m.insert("autor".to_owned(), wart(r, "creator"));
    m.insert("autor_url".to_owned(), wart(r, "creator_url"));
    m.insert("strona".to_owned(), wart(r, "foreign_landing_url"));
    m.insert("serwis".to_owned(), wart(r, "source"));
    m.insert("podglad".to_owned(), wart(r, "url"));
    m.insert("tagi".to_owned(), Value::Array(tagi));
    m.insert("pliki".to_owned(), Value::Array(vec![Value::Object(plik)]));
    Value::Object(m)
}

fn search_audio(query: &str, rodzaj: &str, licencja: &str, n: i64) -> Wynik<Vec<Value>> {
    let (lo, hi) = RODZAJE
        .iter()
        .find(|(k, _, _)| *k == rodzaj)
        .map(|(_, a, b)| (*a, *b))
        .unwrap_or((0.05, 15.0));
    let q = quote_py(query);
    let mut out: Vec<Value> = Vec::new();
    for strona in [1i64, 2] {
        let data = ov_json(&format!(
            "{OPENVERSE}/audio/?q={q}&license={}&source={OV_ZRODLA}&mature=false&page_size=20&page={strona}",
            ov_licencja(licencja)
        ))?;
        if let Some(results) = data.get("results").and_then(Value::as_array) {
            for r in results {
                let it = ov_item(r);
                let kod = it.get("licencja_kod").and_then(Value::as_str).unwrap_or("");
                let sek = it.get("sek").and_then(Value::as_f64).unwrap_or(0.0);
                if ov_na_stronie(kod).is_some() && lo <= sek && sek <= hi && prawda(it.get("podglad")) {
                    out.push(it);
                }
            }
        }
        let page_count = data.get("page_count").and_then(Value::as_i64).unwrap_or(0);
        if out.len() as i64 >= n || strona >= page_count.max(1) {
            break;
        }
    }
    out.sort_by_key(|it| it.get("licencja_kod").and_then(Value::as_str) == Some("by"));
    out.truncate(n.max(0) as usize);
    Ok(out)
}

fn licencja_audio(it: &Value) -> String {
    let kod = it.get("licencja_kod").and_then(Value::as_str).unwrap_or("");
    let wersja = it.get("licencja_wersja").and_then(Value::as_str).unwrap_or("");
    ov_nazwa(kod).replace("{wersja}", wersja)
}

fn sprawdz_strone(it: &Value) -> Wynik<()> {
    let url = it.get("strona").and_then(Value::as_str).unwrap_or("");
    let host = netloc(url);
    if host != "freesound.org" && host != "www.freesound.org" {
        let id = py_str(it.get("id").unwrap_or(&Value::Null));
        return Err(stock(format!(
            "{id}: strona pliku spoza Freesound ({}), licencji nie sprawdzę",
            if url.is_empty() { "brak" } else { url }
        )));
    }
    let bajty = get_bytes(url, &[], 30)?;
    let html = String::from_utf8_lossy(&bajty).into_owned();
    let id = py_str(it.get("id").unwrap_or(&Value::Null));
    let przod: String = html.chars().take(4000).collect();
    if przod.contains("Deleted sound") {
        return Err(stock(format!(
            "{id}: autor usunął dźwięk z Freesound (Openverse wciąż go pokazuje), nie bierzemy"
        )));
    }
    let kod = it.get("licencja_kod").and_then(Value::as_str).unwrap_or("");
    let wersja = it.get("licencja_wersja").and_then(Value::as_str).unwrap_or("");
    let znak = ov_na_stronie(kod).unwrap_or("").replace("{wersja}", wersja);
    if !html.contains(&znak) {
        return Err(stock(format!(
            "{id}: strona pliku nie pokazuje licencji {} {wersja} (mogła się zmienić), nie bierzemy",
            kod.to_uppercase()
        )));
    }
    Ok(())
}

fn szczyt(path: &Path) -> Option<f64> {
    system::ktory(std::ffi::OsStr::new("ffmpeg"), None)?;
    let args: Vec<String> = vec![
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-i".to_owned(),
        path.to_string_lossy().into_owned(),
        "-ac".to_owned(),
        "1".to_owned(),
        "-ar".to_owned(),
        "8000".to_owned(),
        "-f".to_owned(),
        "s16le".to_owned(),
        "-".to_owned(),
    ];
    let wyjscie = Command::new("ffmpeg").args(&args).output().ok()?;
    if !wyjscie_ok(&wyjscie.status) || wyjscie.stdout.is_empty() {
        return None;
    }
    let bajty = &wyjscie.stdout[..wyjscie.stdout.len() / 2 * 2];
    let a: Vec<i16> = bajty
        .as_chunks::<2>()
        .0
        .iter()
        .map(|b| i16::from_le_bytes([b[0], b[1]]))
        .collect();
    let okno = 80usize;
    let mut best: i32 = -1;
    let mut gdzie = 0usize;
    let mut i = 0usize;
    while i < a.len() {
        let koniec = (i + okno).min(a.len());
        let m = a[i..koniec].iter().map(|x| (*x as i32).abs()).max().unwrap_or(0);
        if m > best {
            best = m;
            gdzie = i;
        }
        i += okno;
    }
    Some(zaokraglij(gdzie as f64 / 8000.0, 2))
}

fn wyjscie_ok(s: &std::process::ExitStatus) -> bool {
    s.success()
}

fn dzis_iso() -> String {
    let (rok, mies, dzien, _, _, _) = edytor::czas_lokalny(edytor::czas_teraz());
    format!("{rok:04}-{mies:02}-{dzien:02}")
}

fn deliver(path: &Path, meta: &Value, dest: Option<&Path>) -> Wynik<(PathBuf, Value)> {
    if let Some(dest) = dest {
        fs::create_dir_all(dest)?;
        let nazwa = path.file_name().map(|s| s.to_os_string()).unwrap_or_default();
        let target = dest.join(nazwa);
        if !target.exists() && fs::hard_link(path, &target).is_err() {
            fs::copy(path, &target)?;
        }
        wl::write_json(&target.with_extension("json"), meta)?;
        return Ok((target, meta.clone()));
    }
    Ok((path.to_path_buf(), meta.clone()))
}

fn download_audio(item_id: &str, dest: Option<&Path>) -> Wynik<(PathBuf, Value)> {
    let raw = item_id.split_once(':').map(|(_, r)| r).unwrap_or("");
    if raw.is_empty() || !raw.chars().all(|c| c.is_alphanumeric() || c == '-') {
        return Err(stock(format!(
            "{item_id}: zły identyfikator (openverse:<id> z `szukaj --typ dzwiek`)"
        )));
    }
    let katalog = wl::cache_dir(&["stock", "pliki"])?;
    let path = katalog.join(format!("openverse-{raw}.mp3"));
    let meta_p = path.with_extension("json");
    if path.exists() && fs::metadata(&path).map(|m| m.len() > 0).unwrap_or(false) && meta_p.exists() {
        let tekst = przenosne::czytaj_tekst(&meta_p, Kodowanie::Utf8, 10)?;
        let meta = parsuj_json(&tekst)?;
        return deliver(&path, &meta, dest);
    }
    let it = ov_item(&ov_json(&format!("{OPENVERSE}/audio/{raw}/"))?);
    let kod = it.get("licencja_kod").and_then(Value::as_str).unwrap_or("");
    if ov_na_stronie(kod).is_none() {
        return Err(stock(format!(
            "{item_id}: licencja {} nie nadaje się do filmów (bierzemy CC0, PDM, CC BY)",
            kod.to_uppercase()
        )));
    }
    let serwis = it.get("serwis").and_then(Value::as_str).unwrap_or("");
    if serwis != OV_ZRODLA {
        return Err(stock(format!("{item_id}: źródło {serwis}, bierzemy tylko Freesound")));
    }
    sprawdz_strone(&it)?;
    let podglad = it.get("podglad").and_then(Value::as_str).unwrap_or("");
    let dane = get_bytes(podglad, &[], 120)?;
    przenosne::zapisz_atomowo(&path, &dane, Some(0o644), 10)?;
    let mut meta = Map::new();
    for k in [
        "id",
        "zrodlo",
        "typ",
        "tytul",
        "sek",
        "autor",
        "autor_url",
        "strona",
        "serwis",
        "licencja_url",
        "atrybucja",
    ] {
        meta.insert(k.to_owned(), wart(&it, k));
    }
    meta.insert(
        "plik".to_owned(),
        Value::String(
            path.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
        ),
    );
    meta.insert("licencja".to_owned(), Value::String(licencja_audio(&it)));
    meta.insert("podpis_wymagany".to_owned(), Value::Bool(kod == "by"));
    meta.insert("szczyt".to_owned(), szczyt(&path).map(num).unwrap_or(Value::Null));
    meta.insert("sprawdzono".to_owned(), Value::String(dzis_iso()));
    let meta_v = Value::Object(meta);
    wl::write_json(&meta_p, &meta_v)?;
    deliver(&path, &meta_v, dest)
}

fn polecenie_komorki(src: &Path, filtr: &str, cell: &Path) -> Vec<String> {
    vec![
        "ffmpeg".to_owned(),
        "-y".to_owned(),
        "-i".to_owned(),
        src.to_string_lossy().into_owned(),
        "-filter_complex".to_owned(),
        filtr.to_owned(),
        "-frames:v".to_owned(),
        "1".to_owned(),
        cell.to_string_lossy().into_owned(),
    ]
}

fn polecenie_komorki_vf(src: &Path, filtr: &str, cell: &Path) -> Vec<String> {
    vec![
        "ffmpeg".to_owned(),
        "-y".to_owned(),
        "-i".to_owned(),
        src.to_string_lossy().into_owned(),
        "-vf".to_owned(),
        filtr.to_owned(),
        "-frames:v".to_owned(),
        "1".to_owned(),
        cell.to_string_lossy().into_owned(),
    ]
}

fn fale_arkusz(items: &[Value], out: &Path, cols: usize) -> Wynik<Option<PathBuf>> {
    let tmp = wl::katalog_roboczy("jarvo-fale-")?;
    let wynik = (|| -> Wynik<Option<PathBuf>> {
        let mut cells: Vec<PathBuf> = Vec::new();
        for (i, it) in items.iter().enumerate() {
            let nr = i + 1;
            let src = tmp.join(format!("src{nr}.mp3"));
            let podglad = it.get("podglad").and_then(Value::as_str).unwrap_or("");
            let dane = match get_bytes(podglad, &[], 60) {
                Ok(d) => d,
                Err(BladStock::Stock(_)) => continue,
                Err(inne) => return Err(inne),
            };
            fs::write(&src, &dane)?;
            let cell = tmp.join(format!("cell{:02}.png", cells.len()));
            let sek = it.get("sek").and_then(Value::as_f64).unwrap_or(0.0);
            let kod = it
                .get("licencja_kod")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_uppercase();
            let opis = format!("{nr}  {} s  {kod}", py_float_str(sek));
            let fala = "color=c=0x15171C:s=560x150[t];[0:a]showwavespic=s=560x150:split_channels=0:scale=sqrt:\
                        colors=0x4FD1C5[f];[t][f]overlay=format=auto,pad=580:190:10:34:color=0x15171C";
            let z_tekstem = format!(
                "{fala},drawtext=text='{opis}'{}:x=10:y=6:fontsize=22:fontcolor=white",
                wl::drawtext_kroj()
            );
            if wl::run(&polecenie_komorki(&src, &z_tekstem, &cell), None, true).is_err() {
                wl::run(&polecenie_komorki(&src, fala, &cell), None, true)?;
            }
            cells.push(cell);
        }
        if cells.is_empty() {
            return Ok(None);
        }
        let rows = cells.len().div_ceil(cols);
        if let Some(rodzic) = out.parent()
            && !rodzic.as_os_str().is_empty()
        {
            fs::create_dir_all(rodzic)?;
        }
        wl::run(
            &[
                "ffmpeg".to_owned(),
                "-y".to_owned(),
                "-framerate".to_owned(),
                "1".to_owned(),
                "-i".to_owned(),
                tmp.join("cell%02d.png").to_string_lossy().into_owned(),
                "-vf".to_owned(),
                format!("tile={}x{rows}:padding=4:color=0x0B0D12", cols.min(cells.len())),
                "-frames:v".to_owned(),
                "1".to_owned(),
                out.to_string_lossy().into_owned(),
            ],
            None,
            true,
        )?;
        Ok(Some(out.to_path_buf()))
    })();
    let _ = fs::remove_dir_all(&tmp);
    wynik
}

fn score(item: &Value, fmt: &str, min_sec: f64) -> f64 {
    let Ok((w, h)) = wl::parse_format(fmt) else {
        return 0.0;
    };
    let sw = item.get("szer").and_then(Value::as_f64).unwrap_or(0.0);
    let sh = item.get("wys").and_then(Value::as_f64).unwrap_or(0.0);
    let mut s = 0.0;
    if sw != 0.0 && sh != 0.0 {
        let same = ((sh > sw) == (h > w)) || (sw == sh && w == h);
        s += if same { 3.0 } else { -2.0 };
        let mniejszy = sw.min(sh);
        let docelowy = w.min(h) as f64;
        s += if mniejszy >= docelowy {
            2.0
        } else if mniejszy >= 720.0 {
            0.0
        } else {
            -4.0
        };
    }
    if item.get("typ").and_then(Value::as_str) == Some("wideo") {
        let sec = item.get("sek").and_then(Value::as_f64).unwrap_or(0.0);
        s += if sec >= min_sec { 2.0 } else { -3.0 };
        if sec > 60.0 {
            s -= 0.5;
        }
    }
    s
}

fn search(query: &str, kind: &str, fmt: &str, n: i64, min_sec: f64) -> Wynik<Vec<Value>> {
    let ks = keys();
    if ks.is_empty() {
        return Err(stock(
            "Brak klucza: ustaw PEXELS_API_KEY albo PIXABAY_API_KEY (darmowe; dashboard → Keys).",
        ));
    }
    let mut items: Vec<Value> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    for (prov, key) in &ks {
        match search_provider(prov, key, query, kind, fmt, n) {
            Ok(lista) => items.extend(lista),
            Err(BladStock::Stock(e)) => errors.push(e),
            Err(inne) => return Err(inne),
        }
    }
    if items.is_empty() && !errors.is_empty() {
        return Err(stock(errors.join("; ")));
    }
    items.sort_by(|a, b| {
        score(b, fmt, min_sec)
            .partial_cmp(&score(a, fmt, min_sec))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    items.truncate(n.max(0) as usize);
    Ok(items)
}

fn pick_file(item: &Value, fmt: &str) -> Wynik<Value> {
    let (w, h) = wl::parse_format(fmt)?;
    let need = w.min(h) as f64;
    let files: Vec<Value> = item
        .get("pliki")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter(|f| prawda(f.get("url"))).cloned().collect())
        .unwrap_or_default();
    if files.is_empty() {
        return Err(stock(format!(
            "{}: brak plików do pobrania",
            py_str(item.get("id").unwrap_or(&Value::Null))
        )));
    }
    let pole = |f: &Value| -> f64 {
        f.get("szer").and_then(Value::as_f64).unwrap_or(0.0) * f.get("wys").and_then(Value::as_f64).unwrap_or(0.0)
    };
    let ok: Vec<&Value> = files
        .iter()
        .filter(|f| {
            f.get("szer")
                .and_then(Value::as_f64)
                .unwrap_or(0.0)
                .min(f.get("wys").and_then(Value::as_f64).unwrap_or(0.0))
                >= need
        })
        .collect();
    if !ok.is_empty() {
        let mut best = ok[0];
        let mut bp = pole(best);
        for f in &ok[1..] {
            let p = pole(f);
            if p < bp {
                best = f;
                bp = p;
            }
        }
        return Ok(best.clone());
    }
    let mut best = &files[0];
    let mut bp = pole(best);
    for f in &files[1..] {
        let p = pole(f);
        if p > bp {
            best = f;
            bp = p;
        }
    }
    Ok(best.clone())
}

fn url_suffix(url: &str) -> String {
    let bez_frag = url.split(['?', '#']).next().unwrap_or(url);
    let po_schemat = bez_frag.split_once("://").map(|(_, r)| r).unwrap_or(bez_frag);
    let sciezka = po_schemat.split_once('/').map(|(_, r)| r).unwrap_or("");
    Path::new(sciezka)
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy().to_lowercase()))
        .unwrap_or_default()
}

fn lookup(item_id: &str, kind: &str) -> Wynik<Value> {
    let (prov, raw) = match item_id.split_once(':') {
        Some((p, r)) => (p, r),
        None => (item_id, ""),
    };
    let ks = keys();
    let key = ks.iter().find(|(p, _)| p.as_str() == prov).map(|(_, k)| k.clone());
    let Some(key) = key else {
        return Err(stock(format!("{item_id}: brak klucza {}_API_KEY", prov.to_uppercase())));
    };
    if prov == "pexels" {
        let url = if kind == "wideo" {
            format!("https://api.pexels.com/videos/videos/{raw}")
        } else {
            format!("https://api.pexels.com/v1/photos/{raw}")
        };
        let naglowki = [("Authorization", key.as_str())];
        let v = json_z(&url, &naglowki)?;
        if kind == "wideo" {
            let mut files = Vec::new();
            if let Some(vf) = v.get("video_files").and_then(Value::as_array) {
                for f in vf {
                    if prawda(f.get("link")) && prawda(f.get("width")) {
                        let mut m = Map::new();
                        m.insert("url".to_owned(), wart(f, "link"));
                        m.insert("szer".to_owned(), wart(f, "width"));
                        m.insert("wys".to_owned(), wart(f, "height"));
                        files.push(Value::Object(m));
                    }
                }
            }
            let user = v.get("user").cloned().unwrap_or(Value::Null);
            let mut m = Map::new();
            m.insert("id".to_owned(), Value::String(item_id.to_owned()));
            m.insert("zrodlo".to_owned(), Value::String("pexels".to_owned()));
            m.insert("typ".to_owned(), Value::String("wideo".to_owned()));
            m.insert("szer".to_owned(), wart(&v, "width"));
            m.insert("wys".to_owned(), wart(&v, "height"));
            m.insert("sek".to_owned(), wart(&v, "duration"));
            m.insert("strona".to_owned(), wart(&v, "url"));
            m.insert("autor".to_owned(), wart(&user, "name"));
            m.insert("autor_url".to_owned(), wart(&user, "url"));
            m.insert("pliki".to_owned(), Value::Array(files));
            return Ok(Value::Object(m));
        }
        let src = v.get("src").cloned().unwrap_or(Value::Null);
        let mut plik = Map::new();
        plik.insert("url".to_owned(), wart(&src, "original"));
        plik.insert("szer".to_owned(), wart(&v, "width"));
        plik.insert("wys".to_owned(), wart(&v, "height"));
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::String(item_id.to_owned()));
        m.insert("zrodlo".to_owned(), Value::String("pexels".to_owned()));
        m.insert("typ".to_owned(), Value::String("zdjecie".to_owned()));
        m.insert("szer".to_owned(), wart(&v, "width"));
        m.insert("wys".to_owned(), wart(&v, "height"));
        m.insert("strona".to_owned(), wart(&v, "url"));
        m.insert("autor".to_owned(), wart(&v, "photographer"));
        m.insert("autor_url".to_owned(), wart(&v, "photographer_url"));
        m.insert("pliki".to_owned(), Value::Array(vec![Value::Object(plik)]));
        return Ok(Value::Object(m));
    }
    let base = if kind == "wideo" {
        "https://pixabay.com/api/videos/"
    } else {
        "https://pixabay.com/api/"
    };
    let data = json_z(&format!("{base}?key={key}&id={raw}"), &[])?;
    let hits = data.get("hits").and_then(Value::as_array).cloned().unwrap_or_default();
    let Some(h) = hits.first() else {
        return Err(stock(format!("{item_id}: nie znaleziono")));
    };
    if kind == "wideo" {
        let mut files = Vec::new();
        if let Some(vids) = h.get("videos").and_then(Value::as_object) {
            for f in vids.values() {
                if prawda(f.get("url")) {
                    let mut m = Map::new();
                    m.insert("url".to_owned(), wart(f, "url"));
                    m.insert("szer".to_owned(), wart(f, "width"));
                    m.insert("wys".to_owned(), wart(f, "height"));
                    files.push(Value::Object(m));
                }
            }
        }
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::String(item_id.to_owned()));
        m.insert("zrodlo".to_owned(), Value::String("pixabay".to_owned()));
        m.insert("typ".to_owned(), Value::String("wideo".to_owned()));
        m.insert("sek".to_owned(), wart(h, "duration"));
        m.insert("strona".to_owned(), wart(h, "pageURL"));
        m.insert("autor".to_owned(), wart(h, "user"));
        m.insert("pliki".to_owned(), Value::Array(files));
        return Ok(Value::Object(m));
    }
    let mut plik = Map::new();
    plik.insert("url".to_owned(), wart(h, "largeImageURL"));
    plik.insert("szer".to_owned(), wart(h, "imageWidth"));
    plik.insert("wys".to_owned(), wart(h, "imageHeight"));
    let mut m = Map::new();
    m.insert("id".to_owned(), Value::String(item_id.to_owned()));
    m.insert("zrodlo".to_owned(), Value::String("pixabay".to_owned()));
    m.insert("typ".to_owned(), Value::String("zdjecie".to_owned()));
    m.insert("strona".to_owned(), wart(h, "pageURL"));
    m.insert("autor".to_owned(), wart(h, "user"));
    m.insert("pliki".to_owned(), Value::Array(vec![Value::Object(plik)]));
    Ok(Value::Object(m))
}

fn download(item: &Value, fmt: &str, kind: &str, dest: Option<&Path>) -> Wynik<(PathBuf, Value)> {
    let _ = kind;
    let f = pick_file(item, fmt)?;
    let url = f.get("url").and_then(Value::as_str).unwrap_or("");
    let typ = item.get("typ").and_then(Value::as_str).unwrap_or("");
    let mut ext = url_suffix(url);
    let video: HashSet<&str> = wl::VIDEO_EXT.iter().copied().collect();
    let image: HashSet<&str> = wl::IMAGE_EXT.iter().copied().collect();
    if !video.contains(&ext.as_str()) && !image.contains(&ext.as_str()) {
        ext = if typ == "wideo" {
            ".mp4".to_owned()
        } else {
            ".jpg".to_owned()
        };
    }
    let katalog = wl::cache_dir(&["stock", "pliki"])?;
    let id = py_str(item.get("id").unwrap_or(&Value::Null)).replace(':', "-");
    let szer = f.get("szer").and_then(Value::as_i64).unwrap_or(0);
    let wys = f.get("wys").and_then(Value::as_i64).unwrap_or(0);
    let path = katalog.join(format!("{id}-{szer}x{wys}{ext}"));
    let mut meta = Map::new();
    for k in ["id", "zrodlo", "typ", "strona", "autor", "autor_url", "sek"] {
        meta.insert(k.to_owned(), wart(item, k));
    }
    let zrodlo = item.get("zrodlo").and_then(Value::as_str).unwrap_or("");
    let licencja = LICENSES
        .iter()
        .find(|(k, _)| *k == zrodlo)
        .map(|(_, v)| *v)
        .unwrap_or("");
    meta.insert(
        "plik".to_owned(),
        Value::String(
            path.file_name()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default(),
        ),
    );
    meta.insert("szer".to_owned(), wart(&f, "szer"));
    meta.insert("wys".to_owned(), wart(&f, "wys"));
    meta.insert("fmt".to_owned(), Value::String(fmt.to_owned()));
    meta.insert("licencja".to_owned(), Value::String(licencja.to_owned()));
    if !path.exists() || fs::metadata(&path).map(|m| m.len() == 0).unwrap_or(true) {
        let dane = get_bytes(url, &[], 180)?;
        // Plik tymczasowy zaczyna się od kropki, więc urwane pobieranie nie trafia do szukania po nazwie.
        przenosne::zapisz_atomowo(&path, &dane, Some(0o644), 10)?;
    }
    let meta_v = Value::Object(meta);
    wl::write_json(&path.with_extension("json"), &meta_v)?;
    deliver(&path, &meta_v, dest)
}

fn download_any(item_id: &str, fmt: &str, kind: &str, dest: Option<&Path>) -> Wynik<(PathBuf, Value)> {
    let katalog = wl::cache_dir(&["stock", "pliki"])?;
    let prefiks = item_id.replace(':', "-");
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Ok(rd) = fs::read_dir(&katalog) {
        for wpis in rd.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if nazwa.starts_with(&format!("{prefiks}-")) {
                let p = wpis.path();
                if p.extension().and_then(|e| e.to_str()) != Some("json")
                    && fs::metadata(&p).map(|m| m.len() > 0).unwrap_or(false)
                {
                    kandydaci.push(p);
                }
            }
        }
    }
    kandydaci.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
    if let Some(hit) = kandydaci.into_iter().next() {
        let meta_p = hit.with_extension("json");
        let meta = if meta_p.exists() {
            let t = przenosne::czytaj_tekst(&meta_p, Kodowanie::Utf8, 10)?;
            parsuj_json(&t)?
        } else {
            let mut m = Map::new();
            m.insert("id".to_owned(), Value::String(item_id.to_owned()));
            Value::Object(m)
        };
        return deliver(&hit, &meta, dest);
    }
    let item = lookup(item_id, kind)?;
    download(&item, fmt, kind, dest)
}

fn contact_sheet(items: &[Value], out: &Path, cols: usize) -> Wynik<Option<PathBuf>> {
    let tmp = wl::katalog_roboczy("jarvo-arkusz-")?;
    let wynik = (|| -> Wynik<Option<PathBuf>> {
        let mut cells: Vec<PathBuf> = Vec::new();
        for (i, it) in items.iter().enumerate() {
            let nr = i + 1;
            if !prawda(it.get("podglad")) {
                continue;
            }
            let src = tmp.join(format!("src{nr}.jpg"));
            let podglad = it.get("podglad").and_then(Value::as_str).unwrap_or("");
            let dane = match get_bytes(podglad, &[], 30) {
                Ok(d) => d,
                Err(BladStock::Stock(_)) => continue,
                Err(inne) => return Err(inne),
            };
            fs::write(&src, &dane)?;
            let cell = tmp.join(format!("cell{:02}.png", cells.len()));
            let base =
                "scale=360:360:force_original_aspect_ratio=decrease,pad=380:400:(ow-iw)/2:(oh-ih)/2+14:color=0x15171C";
            let z_etykieta = format!(
                "{base},drawtext=text='{nr}'{}:x=10:y=4:fontsize=26:fontcolor=white:box=1:boxcolor=0xD62D20:boxborderw=6",
                wl::drawtext_kroj()
            );
            if wl::run(&polecenie_komorki_vf(&src, &z_etykieta, &cell), None, true).is_err() {
                wl::run(&polecenie_komorki_vf(&src, base, &cell), None, true)?;
            }
            cells.push(cell);
        }
        if cells.is_empty() {
            return Ok(None);
        }
        let rows = cells.len().div_ceil(cols);
        if let Some(rodzic) = out.parent()
            && !rodzic.as_os_str().is_empty()
        {
            fs::create_dir_all(rodzic)?;
        }
        wl::run(
            &[
                "ffmpeg".to_owned(),
                "-y".to_owned(),
                "-framerate".to_owned(),
                "1".to_owned(),
                "-i".to_owned(),
                tmp.join("cell%02d.png").to_string_lossy().into_owned(),
                "-vf".to_owned(),
                format!("tile={}x{rows}:padding=4:color=0x0B0D12", cols.min(cells.len())),
                "-frames:v".to_owned(),
                "1".to_owned(),
                "-q:v".to_owned(),
                "3".to_owned(),
                out.to_string_lossy().into_owned(),
            ],
            None,
            true,
        )?;
        Ok(Some(out.to_path_buf()))
    })();
    let _ = fs::remove_dir_all(&tmp);
    wynik
}

fn wynik_json(items: &[Value], sheet: Option<&Path>) -> Value {
    let bez_plikow: Vec<Value> = items
        .iter()
        .map(|it| {
            let mut m = Map::new();
            if let Some(o) = it.as_object() {
                for (k, v) in o {
                    if k != "pliki" {
                        m.insert(k.clone(), v.clone());
                    }
                }
            }
            Value::Object(m)
        })
        .collect();
    let mut top = Map::new();
    top.insert("wyniki".to_owned(), Value::Array(bez_plikow));
    top.insert(
        "arkusz".to_owned(),
        sheet
            .map(|p| Value::String(czysc_sciezke(&p.to_string_lossy())))
            .unwrap_or(Value::Null),
    );
    Value::Object(top)
}

pub(crate) fn czysc_sciezke(s: &str) -> String {
    let s = s.replace('\\', "/");
    let absolutna = s.starts_with('/');
    let mut czesci: Vec<&str> = Vec::new();
    for c in s.split('/') {
        match c {
            "" | "." => {}
            inne => czesci.push(inne),
        }
    }
    let polaczone = czesci.join("/");
    if absolutna {
        format!("/{polaczone}")
    } else if polaczone.is_empty() {
        ".".to_owned()
    } else {
        polaczone
    }
}

fn pole_str(pola: &Map<String, Value>, klucz: &str) -> Option<String> {
    match pola.get(klucz) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    let typ = pola.get("typ").and_then(Value::as_str).unwrap_or("wideo").to_owned();
    let format = pola.get("format").and_then(Value::as_str).unwrap_or("9:16").to_owned();
    let rezultat: Wynik<i32> = (|| {
        if cmd == "szukaj" && typ == "dzwiek" {
            let zapytanie = pole_str(&pola, "zapytanie").unwrap_or_default();
            let rodzaj = pola.get("rodzaj").and_then(Value::as_str).unwrap_or("efekt");
            let licencja = pola.get("licencja").and_then(Value::as_str).unwrap_or("cc0");
            let ile = pola.get("ile").and_then(Value::as_i64).unwrap_or(8);
            let items = search_audio(&zapytanie, rodzaj, licencja, ile)?;
            let sheet = match pole_str(&pola, "arkusz") {
                Some(a) => fale_arkusz(&items, Path::new(&a), 2)?,
                None => None,
            };
            if pola.get("json").and_then(Value::as_bool).unwrap_or(false) {
                println!(
                    "{}",
                    fjson::dumps(&wynik_json(&items, sheet.as_deref()), false, false, Some(1))
                );
            } else {
                for (i, it) in items.iter().enumerate() {
                    let nr = i + 1;
                    let id = it.get("id").and_then(Value::as_str).unwrap_or("");
                    let sek = it.get("sek").and_then(Value::as_f64).unwrap_or(0.0);
                    let kod = it
                        .get("licencja_kod")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_uppercase();
                    let tytul = it.get("tytul").and_then(Value::as_str).unwrap_or("");
                    let tytul: String = tytul.chars().take(40).collect();
                    let autor = it.get("autor").and_then(Value::as_str).unwrap_or("?");
                    println!("{nr:>2}. {id:<48} {sek:>6.2} s  {kod:<4} {tytul}  ({autor})");
                }
                if let Some(s) = &sheet {
                    println!(
                        "Arkusz fal: {}  (numery = kolejność powyżej)",
                        czysc_sciezke(&s.to_string_lossy())
                    );
                }
                if items.is_empty() {
                    println!(
                        "Brak wyników: proste słowo po angielsku (whoosh, click, rain, crowd), inny --rodzaj albo --licencja by."
                    );
                } else if items
                    .iter()
                    .any(|it| it.get("licencja_kod").and_then(Value::as_str) == Some("by"))
                {
                    println!("CC BY: podpis autora obowiązkowy (pole `atrybucja` w .json po pobraniu).");
                }
            }
            return Ok(0);
        }
        if cmd == "szukaj" {
            let zapytanie = pole_str(&pola, "zapytanie").unwrap_or_default();
            let ile = pola.get("ile").and_then(Value::as_i64).unwrap_or(8);
            let min_sek = pola.get("min_sek").and_then(Value::as_f64).unwrap_or(4.0);
            let items = search(&zapytanie, &typ, &format, ile, min_sek)?;
            let sheet = match pole_str(&pola, "arkusz") {
                Some(a) => contact_sheet(&items, Path::new(&a), 4)?,
                None => None,
            };
            if pola.get("json").and_then(Value::as_bool).unwrap_or(false) {
                println!(
                    "{}",
                    fjson::dumps(&wynik_json(&items, sheet.as_deref()), false, false, Some(1))
                );
            } else {
                for (i, it) in items.iter().enumerate() {
                    let nr = i + 1;
                    let id = it.get("id").and_then(Value::as_str).unwrap_or("");
                    let szer = py_str(&wart(it, "szer"));
                    let wys = py_str(&wart(it, "wys"));
                    let dur = match it.get("sek").filter(|v| prawda(Some(*v))) {
                        Some(v) => format!(" {}s", py_str(v)),
                        None => String::new(),
                    };
                    let autor = it.get("autor").and_then(Value::as_str).unwrap_or("");
                    let strona = it.get("strona").and_then(Value::as_str).unwrap_or("");
                    println!("{nr:>2}. {id:<18} {szer}×{wys}{dur}  {autor}  {strona}");
                }
                if let Some(s) = &sheet {
                    println!(
                        "Arkusz: {}  (numery = kolejność powyżej)",
                        czysc_sciezke(&s.to_string_lossy())
                    );
                }
                if items.is_empty() {
                    println!("Brak wyników: spróbuj prostszego zapytania po angielsku (np. 'coffee beans').");
                }
            }
            return Ok(0);
        }
        let do_dir = pole_str(&pola, "do").map(PathBuf::from);
        let ids: Vec<String> = pola
            .get("id")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default();
        for item_id in ids {
            if typ == "dzwiek" || item_id.starts_with("openverse:") {
                let (path, meta) = download_audio(&item_id, do_dir.as_deref())?;
                let autor = meta.get("autor").and_then(Value::as_str).unwrap_or("?");
                let licencja = meta.get("licencja").and_then(Value::as_str).unwrap_or("");
                let szczyt = match meta.get("szczyt") {
                    Some(v) if !v.is_null() => py_str(v),
                    _ => "None".to_owned(),
                };
                let mut linia = format!(
                    "{}  ({}, {}; szczyt {} s)",
                    czysc_sciezke(&path.to_string_lossy()),
                    autor,
                    licencja,
                    szczyt
                );
                if meta.get("podpis_wymagany").and_then(Value::as_bool).unwrap_or(false) {
                    let atryb = meta.get("atrybucja").and_then(Value::as_str).unwrap_or("None");
                    linia.push_str(&format!("\n  podpis: {atryb}"));
                }
                println!("{linia}");
                continue;
            }
            let (path, meta) = download_any(&item_id, &format, &typ, do_dir.as_deref())?;
            let autor = meta.get("autor").and_then(Value::as_str).unwrap_or("?");
            let zrodlo = meta.get("zrodlo").and_then(Value::as_str).unwrap_or("");
            println!("{}  ({}, {})", czysc_sciezke(&path.to_string_lossy()), autor, zrodlo);
        }
        Ok(0)
    })();
    match rezultat {
        Ok(kod) => Ok(kod),
        Err(BladStock::Stock(msg)) => {
            eprintln!("✗ {msg}");
            Ok(1)
        }
        Err(BladStock::Inny(b)) => Err(b),
    }
}

pub(crate) fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}

#[cfg(all(test, unix))]
mod testy {
    use super::*;
    use crate::testowe::{Katalog, na_pelnym_dysku, serwer, w_osobnym_procesie};
    use serde_json::json;

    #[test]
    fn urwane_pobieranie_nie_udaje_gotowego_ujecia() {
        let t = Katalog::nowy();
        let pusty = std::ffi::OsStr::new("");
        if w_osobnym_procesie(
            "stock::testy::urwane_pobieranie_nie_udaje_gotowego_ujecia",
            &[
                ("JARVO_WIDEO_CACHE", t.sciezka().as_os_str()),
                ("PEXELS_API_KEY", pusty),
                ("PIXABAY_API_KEY", pusty),
            ],
        )
        .is_some()
        {
            return;
        }
        let url = format!("{}/ujecie.mp4", serwer(vec![7; 300_000]));
        let ujecie = json!({"id": "pexels:7", "typ": "wideo", "pliki": [{"url": url, "szer": 1080, "wys": 1920}]});
        let wynik = na_pelnym_dysku(100_000, || download(&ujecie, "9:16", "wideo", None));
        assert!(wynik.is_err());
        let wynik = download_any("pexels:7", "9:16", "wideo", None);
        assert!(wynik.is_err(), "wzięte za ujęcie: {:?}", wynik.unwrap().0);

        let (plik, _) = download(&ujecie, "9:16", "wideo", None).unwrap();
        assert_eq!(fs::metadata(&plik).unwrap().len(), 300_000);
        assert_eq!(download_any("pexels:7", "9:16", "wideo", None).unwrap().0, plik);
    }

    #[test]
    fn urwany_zapis_zapytania_nie_psuje_nastepnego() {
        let t = Katalog::nowy();
        if w_osobnym_procesie(
            "stock::testy::urwany_zapis_zapytania_nie_psuje_nastepnego",
            &[("JARVO_WIDEO_CACHE", t.sciezka().as_os_str())],
        )
        .is_some()
        {
            return;
        }
        let odpowiedz = json!({"wyniki": vec!["ujęcie"; 2000]});
        let url = serwer(odpowiedz.to_string().into_bytes());
        assert!(na_pelnym_dysku(4096, || json_z(&url, &[])).is_err());
        assert_eq!(json_z(&url, &[]).unwrap(), odpowiedz);
    }

    #[test]
    fn token_openverse_widzi_tylko_wlasciciel_a_pusty_nie_jest_kluczem() {
        use std::os::unix::fs::PermissionsExt;

        let t = Katalog::nowy();
        let plik = t.sciezka().join("openverse-token.json");
        assert!(ov_token(&json!({"expires_in": 60}), "app".to_owned(), &plik, 0.0).is_empty());
        assert!(!plik.exists());

        fs::write(&plik, "stary").unwrap();
        fs::set_permissions(&plik, fs::Permissions::from_mode(0o644)).unwrap();
        let mut obcy = fs::File::open(&plik).unwrap();
        let odpowiedz = json!({"access_token": "tajny-token", "expires_in": 60});
        let naglowki = ov_token(&odpowiedz, "app".to_owned(), &plik, 0.0);
        assert_eq!(naglowki[0].1, "Bearer tajny-token");
        assert!(fs::read_to_string(&plik).unwrap().contains("tajny-token"));
        assert_eq!(fs::metadata(&plik).unwrap().permissions().mode() & 0o777, 0o600);
        let mut widzi = String::new();
        obcy.read_to_string(&mut widzi).unwrap();
        assert_eq!(widzi, "stary", "kto otworzył plik wcześniej, przeczytał token");
    }
}
