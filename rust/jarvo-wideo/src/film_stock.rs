//! Darmowe ujęcia i zdjęcia z Pexels/Pixabay dla `film.py` (część `stock.py` używana przez render i scenorys).
//!
//! Port 1:1 potrzebnych funkcji `profiles/jarvo-wideo/scripts/stock.py`: `search`, `download`, `lookup`,
//! `pick_file`, `score`, cache zapytań 24 h i plików, metadane z licencją. Bez Pythona i PyO3.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};
use url::Url;

use jarvo_rdzen::Blad;
use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona};
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

use crate::bledy::{traceback, BladSkryptu};
use crate::edytor;
use crate::wideo_lib;

const UA: &str = "Jarvo-Wideograf/1.0 (+https://github.com/)";

const LICENCJE_PEXELS: &str = "Licencja Pexels: darmowe użycie komercyjne, bez wymogu podpisu (mile widziany); nie sprzedawać bez zmian, \
nie sugerować poparcia osób z kadru. https://www.pexels.com/license/";
const LICENCJE_PIXABAY: &str = "Licencja Pixabay (Content License): darmowe użycie komercyjne, bez wymogu podpisu; nie sprzedawać \
ani rozpowszechniać samego pliku, rozpoznawalne znaki towarowe nie w reklamie towarów i usług, \
rozpoznawalne osoby nie w złym świetle. https://pixabay.com/service/license-summary/";

static LICZNIK_TMP: AtomicU64 = AtomicU64::new(0);

fn stock_err(tekst: impl Into<String>) -> BladSkryptu {
    traceback("StockError", tekst)
}

fn tekst_err(e: &BladSkryptu) -> Option<String> {
    match e {
        BladSkryptu::Traceback { typ, tekst } if typ == "StockError" => Some(tekst.clone()),
        _ => None,
    }
}

fn jako_obiekt<'a>(v: &'a Value) -> Result<&'a Map<String, Value>, BladSkryptu> {
    v.as_object().ok_or_else(|| {
        traceback(
            "AttributeError",
            format!(
                "'{}' object has no attribute 'get'",
                jarvo_rdzen::fundament::json::typ_pythona(v)
            ),
        )
    })
}

fn lista_z<'a>(v: Option<&'a Value>) -> &'a [Value] {
    v.and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

fn pole_lub_null(m: &Map<String, Value>, k: &str) -> Value {
    m.get(k).cloned().unwrap_or(Value::Null)
}

fn wymagane<'a>(m: &'a Map<String, Value>, k: &str) -> Result<&'a Value, BladSkryptu> {
    m.get(k)
        .ok_or_else(|| traceback("KeyError", format!("'{k}'")))
}

fn obiekt(pary: Vec<(&str, Value)>) -> Value {
    let mut m = Map::new();
    for (k, v) in pary {
        m.insert(k.to_owned(), v);
    }
    Value::Object(m)
}

fn wartosc_f64(v: Option<&Value>) -> f64 {
    let Some(v) = v.filter(|x| prawdziwa(x)) else {
        return 0.0;
    };
    v.as_f64()
        .or_else(|| v.as_i64().map(|x| x as f64))
        .or_else(|| v.as_u64().map(|x| x as f64))
        .unwrap_or(0.0)
}

fn ze_sufiksem(p: &Path, sufiks: &str) -> PathBuf {
    let nazwa = edytor::nazwa_sciezki(p);
    let obecny = edytor::sufiks_sciezki(p);
    let nowa = if obecny.is_empty() {
        format!("{nazwa}{sufiks}")
    } else {
        format!("{}{}", &nazwa[..nazwa.len() - obecny.len()], sufiks)
    };
    edytor::z_nazwa(p, &nowa)
}

fn czytaj_tekst(p: &Path) -> Result<String, BladSkryptu> {
    przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)
}

fn zapisz_tekst(p: &Path, tekst: &str) -> Result<(), BladSkryptu> {
    przenosne::zapisz_platformowo(p, tekst).map_err(BladSkryptu::from)
}

fn teraz_s() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn mtime_s(p: &Path) -> f64 {
    fs::metadata(p)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn quote(s: &str) -> String {
    let mut out = String::new();
    for b in s.as_bytes() {
        let c = *b as char;
        if c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-' | '~' | '/') {
            out.push(c);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn keys() -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    for (prov, zmienna) in [("pexels", "PEXELS_API_KEY"), ("pixabay", "PIXABAY_API_KEY")] {
        let v = std::env::var(zmienna).unwrap_or_default();
        let v = system::py_strip(&v);
        if !v.is_empty() {
            out.push((prov, v.to_owned()));
        }
    }
    out
}

fn netloc(url: &str) -> String {
    match Url::parse(url) {
        Ok(u) => match (u.host_str(), u.port()) {
            (Some(h), Some(p)) => format!("{h}:{p}"),
            (Some(h), None) => h.to_owned(),
            _ => String::new(),
        },
        Err(_) => String::new(),
    }
}

fn _get(url: &str, headers: &[(&str, &str)], timeout: u64) -> Result<Vec<u8>, BladSkryptu> {
    let czas = Duration::from_secs(timeout);
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(czas)
        .timeout_read(czas)
        .timeout_write(czas)
        .build();
    let mut req = agent.get(url).set("User-Agent", UA);
    for (k, v) in headers {
        req = req.set(*k, *v);
    }
    match req.call() {
        Ok(odp) => {
            let mut reader = odp.into_reader();
            let mut dane = Vec::new();
            reader
                .read_to_end(&mut dane)
                .map_err(|e| stock_err(format!("{}: brak połączenia ({e})", netloc(url))))?;
            Ok(dane)
        }
        Err(ureq::Error::Status(kod, _)) => {
            let host = netloc(url);
            if kod == 401 || kod == 403 {
                Err(stock_err(format!("{host}: klucz API odrzucony ({kod})")))
            } else if kod == 429 {
                Err(stock_err(format!(
                    "{host}: limit zapytań (429), spróbuj za chwilę"
                )))
            } else {
                let bez_q = url.split('?').next().unwrap_or(url);
                Err(stock_err(format!("{bez_q}: HTTP {kod}")))
            }
        }
        Err(ureq::Error::Transport(t)) => {
            Err(stock_err(format!(
                "{}: brak połączenia ({})",
                netloc(url),
                t.to_string()
            )))
        }
    }
}

fn _json(url: &str, headers: &[(&str, &str)]) -> Result<Value, BladSkryptu> {
    let katalog = wideo_lib::cache_dir(&["stock", "zapytania"]).map_err(BladSkryptu::from)?;
    let klucz = wideo_lib::digest(&[Value::String(url.to_owned())]);
    let cache = katalog.join(format!("{klucz}.json"));
    let teraz = teraz_s();
    if cache.exists() && mtime_s(&cache) > teraz - 24.0 * 3600.0 {
        let tekst = czytaj_tekst(&cache)?;
        return parsuj_json(&tekst).map_err(BladSkryptu::from);
    }
    let bajty = _get(url, headers, 30)?;
    let tekst = String::from_utf8_lossy(&bajty);
    let dane = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
    let zapis = jarvo_rdzen::fundament::json::dumps(&dane, true, false, None);
    zapisz_tekst(&cache, &zapis)?;
    Ok(dane)
}

fn zagniezdzone(o: &Map<String, Value>, klucz: &str, pod: &str) -> Value {
    match o.get(klucz) {
        Some(Value::Object(m)) => m.get(pod).cloned().unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

fn search_pexels(
    key: &str,
    query: &str,
    kind: &str,
    fmt: &str,
    n: i64,
) -> Result<Vec<Value>, BladSkryptu> {
    let q = quote(query);
    let orient = wideo_lib::orientation(fmt).map_err(BladSkryptu::from)?;
    let per = (n * 2).min(40);
    if kind == "wideo" {
        let url = format!(
            "https://api.pexels.com/videos/search?query={q}&orientation={orient}&per_page={per}&locale=pl-PL"
        );
        let data = _json(&url, &[("Authorization", key)])?;
        let dane = jako_obiekt(&data)?;
        let mut out = Vec::new();
        for v in lista_z(dane.get("videos")) {
            let o = jako_obiekt(v)?;
            let pliki: Vec<Value> = lista_z(o.get("video_files"))
                .iter()
                .filter_map(Value::as_object)
                .filter(|f| {
                    f.get("link").is_some_and(prawdziwa)
                        && f.get("width").is_some_and(prawdziwa)
                        && f.get("height").is_some_and(prawdziwa)
                })
                .map(|f| {
                    obiekt(vec![
                        ("url", pole_lub_null(f, "link")),
                        ("szer", pole_lub_null(f, "width")),
                        ("wys", pole_lub_null(f, "height")),
                        ("fps", pole_lub_null(f, "fps")),
                    ])
                })
                .collect();
            let id = tekst_pythona(wymagane(o, "id")?);
            out.push(obiekt(vec![
                ("id", Value::String(format!("pexels:{id}"))),
                ("zrodlo", Value::String("pexels".to_owned())),
                ("typ", Value::String("wideo".to_owned())),
                ("szer", pole_lub_null(o, "width")),
                ("wys", pole_lub_null(o, "height")),
                ("sek", pole_lub_null(o, "duration")),
                ("podglad", pole_lub_null(o, "image")),
                ("strona", pole_lub_null(o, "url")),
                ("autor", zagniezdzone(o, "user", "name")),
                ("autor_url", zagniezdzone(o, "user", "url")),
                ("pliki", Value::Array(pliki)),
            ]));
        }
        return Ok(out);
    }
    let url = format!(
        "https://api.pexels.com/v1/search?query={q}&orientation={orient}&per_page={per}&locale=pl-PL"
    );
    let data = _json(&url, &[("Authorization", key)])?;
    let dane = jako_obiekt(&data)?;
    let mut out = Vec::new();
    for p in lista_z(dane.get("photos")) {
        let o = jako_obiekt(p)?;
        let id = tekst_pythona(wymagane(o, "id")?);
        let src = o.get("src").and_then(Value::as_object);
        let pliki = vec![obiekt(vec![
            (
                "url",
                src.and_then(|m| m.get("original"))
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
            ("szer", pole_lub_null(o, "width")),
            ("wys", pole_lub_null(o, "height")),
        ])];
        out.push(obiekt(vec![
            ("id", Value::String(format!("pexels:{id}"))),
            ("zrodlo", Value::String("pexels".to_owned())),
            ("typ", Value::String("zdjecie".to_owned())),
            ("szer", pole_lub_null(o, "width")),
            ("wys", pole_lub_null(o, "height")),
            (
                "podglad",
                src.and_then(|m| m.get("medium"))
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
            ("strona", pole_lub_null(o, "url")),
            ("autor", pole_lub_null(o, "photographer")),
            ("autor_url", pole_lub_null(o, "photographer_url")),
            ("alt", pole_lub_null(o, "alt")),
            ("pliki", Value::Array(pliki)),
        ]));
    }
    Ok(out)
}

fn pixabay_orient(fmt: &str) -> Result<&'static str, BladSkryptu> {
    let o = wideo_lib::orientation(fmt).map_err(BladSkryptu::from)?;
    Ok(match o {
        "portrait" => "vertical",
        "landscape" => "horizontal",
        _ => "all",
    })
}

fn search_pixabay(
    key: &str,
    query: &str,
    kind: &str,
    fmt: &str,
    n: i64,
) -> Result<Vec<Value>, BladSkryptu> {
    let q = quote(query);
    let per = (n * 2).max(3).min(50);
    if kind == "wideo" {
        let url = format!(
            "https://pixabay.com/api/videos/?key={key}&q={q}&per_page={per}&lang=pl&safesearch=true"
        );
        let data = _json(&url, &[])?;
        let dane = jako_obiekt(&data)?;
        let mut out = Vec::new();
        for h in lista_z(dane.get("hits")) {
            let o = jako_obiekt(h)?;
            let vids = o.get("videos").and_then(Value::as_object);
            let mut pliki: Vec<Value> = Vec::new();
            if let Some(vm) = vids {
                for f in vm.values() {
                    if let Some(fo) = f.as_object() {
                        if fo.get("url").is_some_and(prawdziwa)
                            && fo.get("width").is_some_and(prawdziwa)
                        {
                            pliki.push(obiekt(vec![
                                ("url", pole_lub_null(fo, "url")),
                                ("szer", pole_lub_null(fo, "width")),
                                ("wys", pole_lub_null(fo, "height")),
                            ]));
                        }
                    }
                }
            }
            let mut thumb = Value::Null;
            for klucz in ["medium", "small", "large"] {
                if let Some(f) = vids.and_then(|m| m.get(klucz)).and_then(Value::as_object) {
                    if let Some(t) = f.get("thumbnail").filter(|x| prawdziwa(x)) {
                        thumb = t.clone();
                        break;
                    }
                }
            }
            let mut big: Option<&Map<String, Value>> = None;
            let mut big_area = f64::NEG_INFINITY;
            for f in &pliki {
                if let Some(fo) = f.as_object() {
                    let area = wartosc_f64(fo.get("szer")) * wartosc_f64(fo.get("wys"));
                    if area > big_area {
                        big_area = area;
                        big = Some(fo);
                    }
                }
            }
            let id = tekst_pythona(wymagane(o, "id")?);
            let user = pole_lub_null(o, "user");
            let user_id = pole_lub_null(o, "user_id");
            out.push(obiekt(vec![
                ("id", Value::String(format!("pixabay:{id}"))),
                ("zrodlo", Value::String("pixabay".to_owned())),
                ("typ", Value::String("wideo".to_owned())),
                (
                    "szer",
                    big.and_then(|m| m.get("szer"))
                        .cloned()
                        .unwrap_or(Value::Null),
                ),
                (
                    "wys",
                    big.and_then(|m| m.get("wys"))
                        .cloned()
                        .unwrap_or(Value::Null),
                ),
                ("sek", pole_lub_null(o, "duration")),
                ("podglad", thumb),
                ("strona", pole_lub_null(o, "pageURL")),
                ("autor", user.clone()),
                (
                    "autor_url",
                    Value::String(format!(
                        "https://pixabay.com/users/{}-{}/",
                        tekst_pythona(&user),
                        tekst_pythona(&user_id)
                    )),
                ),
                ("tagi", pole_lub_null(o, "tags")),
                ("pliki", Value::Array(pliki)),
            ]));
        }
        return Ok(out);
    }
    let orient = pixabay_orient(fmt)?;
    let url = format!(
        "https://pixabay.com/api/?key={key}&q={q}&image_type=photo&orientation={orient}&per_page={per}&lang=pl&safesearch=true"
    );
    let data = _json(&url, &[])?;
    let dane = jako_obiekt(&data)?;
    let mut out = Vec::new();
    for h in lista_z(dane.get("hits")) {
        let o = jako_obiekt(h)?;
        let id = tekst_pythona(wymagane(o, "id")?);
        let pliki = vec![obiekt(vec![
            ("url", pole_lub_null(o, "largeImageURL")),
            ("szer", pole_lub_null(o, "imageWidth")),
            ("wys", pole_lub_null(o, "imageHeight")),
        ])];
        out.push(obiekt(vec![
            ("id", Value::String(format!("pixabay:{id}"))),
            ("zrodlo", Value::String("pixabay".to_owned())),
            ("typ", Value::String("zdjecie".to_owned())),
            ("szer", pole_lub_null(o, "imageWidth")),
            ("wys", pole_lub_null(o, "imageHeight")),
            ("podglad", pole_lub_null(o, "webformatURL")),
            ("strona", pole_lub_null(o, "pageURL")),
            ("autor", pole_lub_null(o, "user")),
            ("tagi", pole_lub_null(o, "tags")),
            ("pliki", Value::Array(pliki)),
        ]));
    }
    Ok(out)
}

fn score(item: &Value, w: i64, h: i64, min_sec: f64) -> f64 {
    let Some(o) = item.as_object() else {
        return 0.0;
    };
    let sw = wartosc_f64(o.get("szer"));
    let sh = wartosc_f64(o.get("wys"));
    let mut s = 0.0f64;
    if sw != 0.0 && sh != 0.0 {
        let same = (sh > sw) == (h > w) || (sw == sh && w == h);
        s += if same { 3.0 } else { -2.0 };
        let krotszy = sw.min(sh);
        let cel = w.min(h) as f64;
        s += if krotszy >= cel {
            2.0
        } else if krotszy >= 720.0 {
            0.0
        } else {
            -4.0
        };
    }
    if o.get("typ").and_then(Value::as_str) == Some("wideo") {
        let sec = wartosc_f64(o.get("sek"));
        s += if sec >= min_sec { 2.0 } else { -3.0 };
        if sec > 60.0 {
            s -= 0.5;
        }
    }
    s
}

pub fn search(
    query: &str,
    kind: &str,
    fmt: &str,
    n: usize,
    min_sec: f64,
) -> Result<Vec<Value>, BladSkryptu> {
    let ks = keys();
    if ks.is_empty() {
        return Err(stock_err(
            "Brak klucza: ustaw PEXELS_API_KEY albo PIXABAY_API_KEY (darmowe; dashboard → Keys).",
        ));
    }
    let (w, h) = wideo_lib::parse_format(fmt).map_err(BladSkryptu::from)?;
    let mut items: Vec<Value> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    for (prov, key) in ks {
        let wynik = match prov {
            "pexels" => search_pexels(&key, query, kind, fmt, n as i64),
            "pixabay" => search_pixabay(&key, query, kind, fmt, n as i64),
            _ => Ok(Vec::new()),
        };
        match wynik {
            Ok(mut lista) => items.append(&mut lista),
            Err(e) => match tekst_err(&e) {
                Some(t) => errors.push(t),
                None => return Err(e),
            },
        }
    }
    if items.is_empty() && !errors.is_empty() {
        return Err(stock_err(errors.join("; ")));
    }
    let mut pary: Vec<(Value, f64)> = items
        .into_iter()
        .map(|it| {
            let sc = score(&it, w, h, min_sec);
            (it, sc)
        })
        .collect();
    pary.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let mut out: Vec<Value> = pary.into_iter().map(|(v, _)| v).collect();
    out.truncate(n);
    Ok(out)
}

fn pick_file(item: &Value, fmt: &str) -> Result<Value, BladSkryptu> {
    let o = jako_obiekt(item)?;
    let (w, h) = wideo_lib::parse_format(fmt).map_err(BladSkryptu::from)?;
    let need = w.min(h) as f64;
    let pliki: Vec<&Value> = lista_z(o.get("pliki"))
        .iter()
        .filter(|f| {
            f.as_object()
                .and_then(|fo| fo.get("url"))
                .is_some_and(prawdziwa)
        })
        .collect();
    if pliki.is_empty() {
        let id = tekst_pythona(wymagane(o, "id")?);
        return Err(stock_err(format!("{id}: brak plików do pobrania")));
    }
    let ok: Vec<&Value> = pliki
        .iter()
        .copied()
        .filter(|f| {
            let fo = f.as_object();
            let sw = fo.map(|m| wartosc_f64(m.get("szer"))).unwrap_or(0.0);
            let sh = fo.map(|m| wartosc_f64(m.get("wys"))).unwrap_or(0.0);
            sw.min(sh) >= need
        })
        .collect();
    let wybrane: &Vec<&Value> = if ok.is_empty() { &pliki } else { &ok };
    let mut najlepszy: Option<&Value> = None;
    let mut najlepsza = if ok.is_empty() {
        f64::NEG_INFINITY
    } else {
        f64::INFINITY
    };
    for &f in wybrane {
        let fo = f.as_object();
        let area = fo.map(|m| wartosc_f64(m.get("szer")) * wartosc_f64(m.get("wys"))).unwrap_or(0.0);
        if ok.is_empty() {
            if area > najlepsza {
                najlepsza = area;
                najlepszy = Some(f);
            }
        } else if area < najlepsza {
            najlepsza = area;
            najlepszy = Some(f);
        }
    }
    najlepszy
        .cloned()
        .ok_or_else(|| stock_err("brak plików do pobrania"))
}

fn lookup(item_id: &str, kind: &str) -> Result<Value, BladSkryptu> {
    let (prov, raw) = match item_id.split_once(':') {
        Some((a, b)) => (a, b),
        None => (item_id, ""),
    };
    let ks = keys();
    let Some(key) = ks
        .iter()
        .find(|(p, _)| *p == prov)
        .map(|(_, k)| k.clone())
    else {
        return Err(stock_err(format!(
            "{item_id}: brak klucza {}_API_KEY",
            prov.to_uppercase()
        )));
    };
    if prov == "pexels" {
        let url = if kind == "wideo" {
            format!("https://api.pexels.com/videos/videos/{raw}")
        } else {
            format!("https://api.pexels.com/v1/photos/{raw}")
        };
        let data = _json(&url, &[("Authorization", key.as_str())])?;
        let v = jako_obiekt(&data)?;
        if kind == "wideo" {
            let pliki: Vec<Value> = lista_z(v.get("video_files"))
                .iter()
                .filter_map(Value::as_object)
                .filter(|f| {
                    f.get("link").is_some_and(prawdziwa) && f.get("width").is_some_and(prawdziwa)
                })
                .map(|f| {
                    obiekt(vec![
                        ("url", pole_lub_null(f, "link")),
                        ("szer", pole_lub_null(f, "width")),
                        ("wys", pole_lub_null(f, "height")),
                    ])
                })
                .collect();
            return Ok(obiekt(vec![
                ("id", Value::String(item_id.to_owned())),
                ("zrodlo", Value::String("pexels".to_owned())),
                ("typ", Value::String("wideo".to_owned())),
                ("szer", pole_lub_null(v, "width")),
                ("wys", pole_lub_null(v, "height")),
                ("sek", pole_lub_null(v, "duration")),
                ("strona", pole_lub_null(v, "url")),
                ("autor", zagniezdzone(v, "user", "name")),
                ("autor_url", zagniezdzone(v, "user", "url")),
                ("pliki", Value::Array(pliki)),
            ]));
        }
        let src = v.get("src").and_then(Value::as_object);
        let pliki = vec![obiekt(vec![
            (
                "url",
                src.and_then(|m| m.get("original"))
                    .cloned()
                    .unwrap_or(Value::Null),
            ),
            ("szer", pole_lub_null(v, "width")),
            ("wys", pole_lub_null(v, "height")),
        ])];
        return Ok(obiekt(vec![
            ("id", Value::String(item_id.to_owned())),
            ("zrodlo", Value::String("pexels".to_owned())),
            ("typ", Value::String("zdjecie".to_owned())),
            ("szer", pole_lub_null(v, "width")),
            ("wys", pole_lub_null(v, "height")),
            ("strona", pole_lub_null(v, "url")),
            ("autor", pole_lub_null(v, "photographer")),
            ("autor_url", pole_lub_null(v, "photographer_url")),
            ("pliki", Value::Array(pliki)),
        ]));
    }
    let base = if kind == "wideo" {
        "https://pixabay.com/api/videos/"
    } else {
        "https://pixabay.com/api/"
    };
    let url = format!("{base}?key={key}&id={raw}");
    let data = _json(&url, &[])?;
    let dane = jako_obiekt(&data)?;
    let hits = lista_z(dane.get("hits"));
    let Some(h) = hits.first() else {
        return Err(stock_err(format!("{item_id}: nie znaleziono")));
    };
    let o = jako_obiekt(h)?;
    if kind == "wideo" {
        let mut pliki: Vec<Value> = Vec::new();
        if let Some(vm) = o.get("videos").and_then(Value::as_object) {
            for f in vm.values() {
                if let Some(fo) = f.as_object() {
                    if fo.get("url").is_some_and(prawdziwa) {
                        pliki.push(obiekt(vec![
                            ("url", pole_lub_null(fo, "url")),
                            ("szer", pole_lub_null(fo, "width")),
                            ("wys", pole_lub_null(fo, "height")),
                        ]));
                    }
                }
            }
        }
        return Ok(obiekt(vec![
            ("id", Value::String(item_id.to_owned())),
            ("zrodlo", Value::String("pixabay".to_owned())),
            ("typ", Value::String("wideo".to_owned())),
            ("sek", pole_lub_null(o, "duration")),
            ("strona", pole_lub_null(o, "pageURL")),
            ("autor", pole_lub_null(o, "user")),
            ("pliki", Value::Array(pliki)),
        ]));
    }
    let pliki = vec![obiekt(vec![
        ("url", pole_lub_null(o, "largeImageURL")),
        ("szer", pole_lub_null(o, "imageWidth")),
        ("wys", pole_lub_null(o, "imageHeight")),
    ])];
    Ok(obiekt(vec![
        ("id", Value::String(item_id.to_owned())),
        ("zrodlo", Value::String("pixabay".to_owned())),
        ("typ", Value::String("zdjecie".to_owned())),
        ("strona", pole_lub_null(o, "pageURL")),
        ("autor", pole_lub_null(o, "user")),
        ("pliki", Value::Array(pliki)),
    ]))
}

fn meta_z_pliku(p: &Path) -> Result<Map<String, Value>, BladSkryptu> {
    let tekst = czytaj_tekst(p)?;
    let val = parsuj_json(&tekst).map_err(BladSkryptu::from)?;
    match val {
        Value::Object(m) => Ok(m),
        inne => Err(traceback(
            "TypeError",
            format!(
                "'{}' object is not a mapping",
                jarvo_rdzen::fundament::json::typ_pythona(&inne)
            ),
        )),
    }
}

fn url_sciezka(url: &str) -> String {
    if let Ok(u) = Url::parse(url) {
        return u.path().to_owned();
    }
    let bez = url.split(['?', '#']).next().unwrap_or(url);
    match bez.find("://") {
        Some(i) => {
            let po = &bez[i + 3..];
            match po.find('/') {
                Some(j) => po[j..].to_owned(),
                None => String::new(),
            }
        }
        None => bez.to_owned(),
    }
}

fn licencja(zrodlo: &str) -> Result<String, BladSkryptu> {
    match zrodlo {
        "pexels" => Ok(LICENCJE_PEXELS.to_owned()),
        "pixabay" => Ok(LICENCJE_PIXABAY.to_owned()),
        inne => Err(traceback("KeyError", format!("'{inne}'"))),
    }
}

fn skopiuj2(src: &Path, target: &Path) -> Result<(), BladSkryptu> {
    fs::copy(src, target).map(|_| ()).map_err(|e| {
        let p = if e.kind() == std::io::ErrorKind::NotFound {
            src
        } else {
            target
        };
        BladSkryptu::from(Blad::systemu(e, p))
    })
}

fn _deliver(
    path: &Path,
    meta: Map<String, Value>,
    dest: Option<&Path>,
) -> Result<(PathBuf, Map<String, Value>), BladSkryptu> {
    let Some(dest) = dest else {
        return Ok((path.to_path_buf(), meta));
    };
    fs::create_dir_all(dest).map_err(|e| BladSkryptu::from(Blad::systemu(e, dest)))?;
    let nazwa = edytor::nazwa_sciezki(path);
    let target = dest.join(&nazwa);
    if !target.exists() {
        if fs::hard_link(path, &target).is_err() {
            skopiuj2(path, &target)?;
        }
    }
    let meta_json = ze_sufiksem(&target, ".json");
    wideo_lib::write_json(&meta_json, &Value::Object(meta.clone())).map_err(BladSkryptu::from)?;
    Ok((target, meta))
}

pub fn download(
    item: &Value,
    fmt: &str,
    kind: &str,
    dest: Option<&Path>,
) -> Result<(PathBuf, Map<String, Value>), BladSkryptu> {
    let mut przedmiot = item.clone();
    if let Some(id) = item.as_str() {
        let katalog = wideo_lib::cache_dir(&["stock", "pliki"]).map_err(BladSkryptu::from)?;
        let prefiks = format!("{}-", id.replace(':', "-"));
        let mut kandydaci: Vec<PathBuf> = Vec::new();
        if let Ok(rd) = fs::read_dir(&katalog) {
            for e in rd.flatten() {
                let p = e.path();
                let nazwa = edytor::nazwa_sciezki(&p);
                if nazwa.starts_with(&prefiks) {
                    kandydaci.push(p);
                }
            }
        }
        kandydaci.sort_by(|a, b| edytor::tekst_sciezki(a).cmp(&edytor::tekst_sciezki(b)));
        let hit = kandydaci.into_iter().find(|p| {
            edytor::sufiks_sciezki(p) != ".json"
                && fs::metadata(p).map(|m| m.len() > 0).unwrap_or(false)
        });
        if let Some(hit) = hit {
            let meta_p = ze_sufiksem(&hit, ".json");
            let meta = if meta_p.exists() {
                meta_z_pliku(&meta_p)?
            } else {
                let mut m = Map::new();
                m.insert("id".to_owned(), Value::String(id.to_owned()));
                m
            };
            return _deliver(&hit, meta, dest);
        }
        przedmiot = lookup(id, kind)?;
    }
    let item_obj = jako_obiekt(&przedmiot)?;
    let f = pick_file(&przedmiot, fmt)?;
    let f_obj = jako_obiekt(&f)?;
    let url = wymagane(f_obj, "url")?;
    let url_s = url
        .as_str()
        .ok_or_else(|| traceback("TypeError", "url musi być napisem"))?;
    let dom_ext = if item_obj.get("typ").and_then(Value::as_str) == Some("wideo") {
        ".mp4"
    } else {
        ".jpg"
    };
    let sciezka_url = url_sciezka(url_s);
    let mut ext = edytor::sufiks_sciezki(Path::new(&sciezka_url)).to_lowercase();
    if ext.is_empty() {
        ext = dom_ext.to_owned();
    }
    if !wideo_lib::VIDEO_EXT.contains(&ext.as_str()) && !wideo_lib::IMAGE_EXT.contains(&ext.as_str())
    {
        ext = dom_ext.to_owned();
    }
    let id_s = tekst_pythona(wymagane(item_obj, "id")?);
    let id_nazwa = id_s.replace(':', "-");
    let szer = pole_lub_null(f_obj, "szer");
    let wys = pole_lub_null(f_obj, "wys");
    let katalog = wideo_lib::cache_dir(&["stock", "pliki"]).map_err(BladSkryptu::from)?;
    let path = katalog.join(format!(
        "{}-{}x{}{}",
        id_nazwa,
        tekst_pythona(&szer),
        tekst_pythona(&wys),
        ext
    ));
    let zrodlo = item_obj
        .get("zrodlo")
        .and_then(Value::as_str)
        .unwrap_or("");
    let mut meta = Map::new();
    for k in ["id", "zrodlo", "typ", "strona", "autor", "autor_url", "sek"] {
        meta.insert(k.to_owned(), pole_lub_null(item_obj, k));
    }
    meta.insert(
        "plik".to_owned(),
        Value::String(edytor::nazwa_sciezki(&path)),
    );
    meta.insert("szer".to_owned(), szer);
    meta.insert("wys".to_owned(), wys);
    meta.insert("fmt".to_owned(), Value::String(fmt.to_owned()));
    meta.insert("licencja".to_owned(), Value::String(licencja(zrodlo)?));
    if !path.exists() || fs::metadata(&path).map(|m| m.len() == 0).unwrap_or(true) {
        let bajty = _get(url_s, &[], 180)?;
        let numer = LICZNIK_TMP.fetch_add(1, Ordering::Relaxed);
        let tmp = katalog.join(format!(
            ".pobierz-{}-{numer}{ext}",
            std::process::id()
        ));
        fs::write(&tmp, &bajty).map_err(|e| BladSkryptu::from(Blad::systemu(e, &tmp)))?;
        przenosne::zamien(&tmp, &path)
            .map_err(|e| BladSkryptu::from(Blad::systemu2(e, &tmp, &path)))?;
    }
    let meta_json = ze_sufiksem(&path, ".json");
    wideo_lib::write_json(&meta_json, &Value::Object(meta.clone())).map_err(BladSkryptu::from)?;
    _deliver(&path, meta, dest)
}
