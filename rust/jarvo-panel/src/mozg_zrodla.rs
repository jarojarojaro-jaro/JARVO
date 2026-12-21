//! Źródła Mózgu aplikacji Jarvo (`hq/plugin/mozg_zrodla.py`): `GET /mozg/zrodla`, `GET /mozg/{klucz}` i
//! `GET /mozg/{klucz}/notatka` bez prefiksu wtyczki. Rodzic dokłada prefiks, uwierzytelnienie i CSRF zapisu.
//! Odczyt tylko z panelu (`crate::odmowa_odczytu`), konfiguracja, grafy i notatki czytane z dysku w
//! `tokio::task::spawn_blocking`, bez Pythona.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use axum::Router;
use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona};
use jarvo_rdzen::hq_hq_core;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;
use percent_encoding::percent_decode_str;
use serde_json::{Map, Number, Value};
use tokio::task::spawn_blocking;

const GRAF_MAKS: u64 = 16 * 1024 * 1024;
const NOTATKA_MAKS: u64 = 2 * 1024 * 1024;
const KLUCZ_MAKS: usize = 40;
const ID_MAKS: usize = 300;
const POLE_MAKS: usize = 400;
const POLA_WEZLA: [&str; 7] = ["tytul", "krotki", "folder", "typ", "status", "zmieniono", "opis"];

#[derive(Debug)]
enum BladGradu {
    Zly,
    Wewnetrzny,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Sygnatura {
    sciezka: PathBuf,
    mtime_ns: i128,
    rozmiar: u64,
}

#[derive(Debug)]
struct Wpis {
    klucz: String,
    nazwa: String,
    nazwa_en: String,
    notatka_url: String,
    widok_3d: String,
    graf: PathBuf,
    notatki: Option<PathBuf>,
    rozmowca: Option<String>,
    kategorie: Vec<Value>,
}

#[derive(Debug)]
struct Zrodla {
    konfig: PathBuf,
    pamiec: Mutex<HashMap<String, (Sygnatura, Arc<Value>)>>,
}

impl Zrodla {
    fn nowe(konfig: PathBuf) -> Self {
        Zrodla {
            konfig,
            pamiec: Mutex::new(HashMap::new()),
        }
    }

    fn lista(&self) -> Vec<Value> {
        let dane = czytaj_json(&self.konfig);
        let ks = match dane.as_ref() {
            Some(Value::Object(mapa)) => kategorie(mapa.get("kategorie")),
            _ => Vec::new(),
        };
        let mut wynik = Vec::new();
        let mut skarbiec = Map::new();
        skarbiec.insert("klucz".to_owned(), Value::String("jarvo".to_owned()));
        skarbiec.insert("nazwa".to_owned(), Value::String("Skarbiec Jarva".to_owned()));
        skarbiec.insert("nazwa_en".to_owned(), Value::String("Jarvo's vault".to_owned()));
        skarbiec.insert("rodzaj".to_owned(), Value::String("skarbiec".to_owned()));
        if !ks.is_empty() {
            skarbiec.insert("kategorie".to_owned(), Value::Array(ks));
        }
        wynik.push(Value::Object(skarbiec));
        for wpis in wczytaj_z_danych(dane.as_ref()) {
            wynik.push(wpis_json(&wpis));
        }
        wynik
    }

    fn graf(&self, klucz: &str) -> Result<Option<Arc<Value>>, BladGradu> {
        let wpisy = wczytaj_konfig(&self.konfig);
        let Some(wpis) = wpisy.into_iter().find(|w| w.klucz == klucz) else {
            return Ok(None);
        };
        let p = wpis.graf;
        let meta = match std::fs::metadata(&p) {
            Ok(meta) => meta,
            Err(_) => return Ok(None),
        };
        if !meta.is_file() {
            return Ok(None);
        }
        if meta.len() > GRAF_MAKS {
            return Err(BladGradu::Zly);
        }
        let sygnatura = Sygnatura {
            sciezka: p.clone(),
            mtime_ns: mtime_ns(&meta),
            rozmiar: meta.len(),
        };
        {
            let pamiec = self.pamiec.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((znak, graf)) = pamiec.get(klucz) {
                if znak == &sygnatura {
                    return Ok(Some(graf.clone()));
                }
            }
        }
        let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10).map_err(|_| BladGradu::Zly)?;
        let dane: Value = serde_json::from_str(&tekst).map_err(|_| BladGradu::Zly)?;
        let graf = Arc::new(normalizuj(&dane)?);
        let mut pamiec = self.pamiec.lock().unwrap_or_else(|e| e.into_inner());
        pamiec.insert(klucz.to_owned(), (sygnatura, graf.clone()));
        Ok(Some(graf))
    }

    fn notatka(&self, klucz: &str, nid: &str) -> Option<Value> {
        let wpisy = wczytaj_konfig(&self.konfig);
        let wpis = wpisy.iter().find(|w| w.klucz == klucz)?;
        let notatki = wpis.notatki.as_ref()?;
        if nid.is_empty()
            || nid.chars().count() > ID_MAKS
            || nid.starts_with('/')
            || nid.contains('\\')
            || nid.split('/').any(|c| c.is_empty() || c == "." || c == "..")
        {
            return None;
        }
        let kat = system::realpath(notatki.as_os_str()).ok()?;
        let kat = system::pathlib(kat.as_os_str());
        let cel = kat.join(format!("{nid}.md"));
        let cel = system::pathlib(cel.as_os_str());
        let p = system::realpath(cel.as_os_str()).ok()?;
        let p = system::pathlib(p.as_os_str());
        if !hq_hq_core::within(&p, &kat) {
            return None;
        }
        let meta = std::fs::metadata(&p).ok()?;
        if !meta.is_file() || meta.len() > NOTATKA_MAKS {
            return None;
        }
        let bajty = przenosne::czytaj(&p, 10).ok()?;
        let tekst = String::from_utf8_lossy(&bajty);
        let mut tresc = przenosne::nowe_linie(&tekst).into_owned();
        if tresc.starts_with("---\n")
            && let Some(koniec) = tresc[4..].find("\n---\n")
        {
            tresc = tresc[4 + koniec + 5..].to_owned();
        }
        let mut mapa = Map::new();
        mapa.insert("id".to_owned(), Value::String(nid.to_owned()));
        mapa.insert("tresc".to_owned(), Value::String(tresc));
        Some(Value::Object(mapa))
    }
}

fn czytaj_json(plik: &Path) -> Option<Value> {
    let tekst = przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10).ok()?;
    serde_json::from_str(&tekst).ok()
}

fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn przytnij(s: &str, maks: usize) -> String {
    s.chars().take(maks).collect()
}

/// `KLUCZ.match`: `^[a-z0-9-]{1,40}$` z `$` Pythona przed końcową nową linią.
fn pasuje_klucz(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    !s.is_empty()
        && s.len() <= KLUCZ_MAKS
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// `ROZMOWCA.match`: `^s:[a-z0-9_-]{1,40}$`.
fn pasuje_rozmowca(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    let Some(reszta) = s.strip_prefix("s:") else {
        return false;
    };
    !reszta.is_empty()
        && reszta.len() <= KLUCZ_MAKS
        && reszta
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// `IKONA.match`: `^[a-z]{1,16}$`.
fn pasuje_ikona(s: &str) -> bool {
    let s = s.strip_suffix('\n').unwrap_or(s);
    !s.is_empty() && s.len() <= 16 && s.bytes().all(|b| b.is_ascii_lowercase())
}

fn adres(u: Option<&Value>) -> String {
    let surowy = str_or_empty(u);
    let tekst = system::py_strip(&surowy);
    let reszta = if let Some(r) = tekst.strip_prefix("http://") {
        r
    } else if let Some(r) = tekst.strip_prefix("https://") {
        r
    } else {
        return String::new();
    };
    if reszta.is_empty()
        || reszta
            .chars()
            .any(|c| system::py_isspace(c) || matches!(c, '"' | '\'' | '<' | '>'))
    {
        return String::new();
    }
    tekst.to_owned()
}

fn start(u: &str) -> String {
    let (schemat, reszta) = if let Some(r) = u.strip_prefix("http://") {
        ("http", r)
    } else if let Some(r) = u.strip_prefix("https://") {
        ("https", r)
    } else {
        return String::new();
    };
    let host = match reszta.find('/') {
        Some(i) => &reszta[..i],
        None => reszta,
    };
    if host.is_empty() {
        return String::new();
    }
    format!("{schemat}://{host}/")
}

fn klucz(nazwa: &str, zajete: &HashSet<String>) -> String {
    let male = nazwa.to_lowercase();
    let zamienione: String = male
        .chars()
        .map(|c| match c {
            'ą' => 'a',
            'ć' => 'c',
            'ę' => 'e',
            'ł' => 'l',
            'ń' => 'n',
            'ó' => 'o',
            'ś' => 's',
            'ź' => 'z',
            'ż' => 'z',
            c => c,
        })
        .collect();
    let mut z_separatorami = String::with_capacity(zamienione.len());
    let mut w_zakazie = false;
    for c in zamienione.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            z_separatorami.push(c);
            w_zakazie = false;
        } else if !w_zakazie {
            z_separatorami.push('-');
            w_zakazie = true;
        }
    }
    let baza_trim = z_separatorami.trim_matches('-');
    let baza = if baza_trim.is_empty() {
        "zrodlo".to_owned()
    } else {
        przytnij(baza_trim, 32)
    };
    let mut k = baza.clone();
    let mut i = 2usize;
    while zajete.contains(&k) || k == "jarvo" || k == "zrodla" {
        k = format!("{baza}-{i}");
        i += 1;
    }
    k
}

fn kategorie(lista: Option<&Value>) -> Vec<Value> {
    let mut wynik = Vec::new();
    let mut zajete = HashSet::new();
    let Some(Value::Array(lista)) = lista else {
        return wynik;
    };
    for d in lista {
        let Some(obj) = d.as_object() else {
            continue;
        };
        let Some(nazwa_v) = obj.get("nazwa") else {
            continue;
        };
        let sprawdzenie = if prawdziwa(nazwa_v) {
            tekst_pythona(nazwa_v)
        } else {
            String::new()
        };
        if system::py_strip(&sprawdzenie).is_empty() {
            continue;
        }
        let Some(Value::Array(foldery)) = obj.get("foldery") else {
            continue;
        };
        let nazwa_full = tekst_pythona(nazwa_v);
        let nazwa = przytnij(system::py_strip(&nazwa_full), 40);
        let k = klucz(&nazwa, &zajete);
        let foldery_wynik: Vec<Value> = foldery
            .iter()
            .filter_map(|f| match f {
                Value::String(s) if !s.contains('/') && s.chars().count() <= 60 => {
                    Some(Value::String(s.clone()))
                }
                _ => None,
            })
            .take(20)
            .collect();
        let mut w = Map::new();
        w.insert("k".to_owned(), Value::String(k.clone()));
        w.insert("nazwa".to_owned(), Value::String(nazwa));
        w.insert("foldery".to_owned(), Value::Array(foldery_wynik));
        zajete.insert(k);
        for (pole, ile) in [("nazwa_en", 40usize), ("opis", 160), ("opis_en", 160)] {
            if let Some(Value::String(s)) = obj.get(pole) {
                let tekst = system::py_strip(s);
                if !tekst.is_empty() {
                    w.insert(pole.to_owned(), Value::String(przytnij(tekst, ile)));
                }
            }
        }
        if let Some(Value::String(s)) = obj.get("ikona")
            && pasuje_ikona(s)
        {
            w.insert("ikona".to_owned(), Value::String(s.clone()));
        }
        if matches!(obj.get("drugorzedna"), Some(Value::Bool(true))) {
            w.insert("drugorzedna".to_owned(), Value::Bool(true));
        }
        wynik.push(Value::Object(w));
        if wynik.len() == 12 {
            break;
        }
    }
    wynik
}

fn normalizuj(dane: &Value) -> Result<Value, BladGradu> {
    let obj = dane.as_object().ok_or(BladGradu::Zly)?;
    let wezly_we = match obj.get("wezly") {
        Some(Value::Array(lista)) => lista,
        _ => match obj.get("nodes") {
            Some(Value::Array(lista)) => lista,
            _ => return Err(BladGradu::Zly),
        },
    };
    let linki_we = match obj.get("linki") {
        Some(Value::Array(lista)) => Some(lista),
        _ => match obj.get("links") {
            Some(Value::Array(lista)) => Some(lista),
            _ => None,
        },
    };
    let mut wezly = Vec::new();
    let mut ids = HashSet::new();
    for n in wezly_we {
        let Some(n_obj) = n.as_object() else {
            continue;
        };
        let Some(Value::String(id_pelny)) = n_obj.get("id") else {
            continue;
        };
        if id_pelny.is_empty() || ids.contains(id_pelny) {
            continue;
        }
        ids.insert(id_pelny.clone());
        let id_krotki = przytnij(id_pelny, ID_MAKS);
        let mut w = Map::new();
        w.insert("id".to_owned(), Value::String(id_krotki.clone()));
        w.insert(
            "hub".to_owned(),
            Value::Bool(n_obj.get("hub").is_some_and(prawdziwa)),
        );
        for p in POLA_WEZLA {
            if let Some(Value::String(s)) = n_obj.get(p) {
                w.insert(p.to_owned(), Value::String(przytnij(s, POLE_MAKS)));
            }
        }
        if !w.contains_key("tytul") {
            let tytul = id_krotki
                .rsplit_once('/')
                .map_or(id_krotki.as_str(), |(_, ostatni)| ostatni);
            w.insert("tytul".to_owned(), Value::String(tytul.to_owned()));
        }
        if !w.contains_key("folder") {
            let folder = id_krotki
                .split_once('/')
                .map_or("", |(pierwszy, _)| pierwszy);
            w.insert("folder".to_owned(), Value::String(folder.to_owned()));
        }
        let st = n_obj.get("we").or_else(|| n_obj.get("stopien"));
        if let Some(Value::Number(num)) = st
            && let Some(we) = liczba_we(num)
        {
            w.insert("we".to_owned(), we);
        }
        wezly.push(Value::Object(w));
    }
    let mut linki = Vec::new();
    for link in linki_we.into_iter().flatten() {
        let Some(l_obj) = link.as_object() else {
            continue;
        };
        let z_val = l_obj.get("z").or_else(|| l_obj.get("source"));
        let do_val = l_obj.get("do").or_else(|| l_obj.get("target"));
        let z = match z_val {
            Some(Value::Object(mapa)) => mapa.get("id"),
            Some(v) => Some(v),
            None => None,
        };
        let do_ = match do_val {
            Some(Value::Object(mapa)) => mapa.get("id"),
            Some(v) => Some(v),
            None => None,
        };
        if matches!(z, Some(Value::Array(_)) | Some(Value::Object(_))) {
            return Err(BladGradu::Wewnetrzny);
        }
        let Some(Value::String(z_s)) = z else {
            continue;
        };
        if !ids.contains(z_s) {
            continue;
        }
        if matches!(do_, Some(Value::Array(_)) | Some(Value::Object(_))) {
            return Err(BladGradu::Wewnetrzny);
        }
        let Some(Value::String(do_s)) = do_ else {
            continue;
        };
        if !ids.contains(do_s) || z_s == do_s {
            continue;
        }
        let auto = l_obj.get("auto").is_some_and(prawdziwa);
        let mut m = Map::new();
        m.insert("z".to_owned(), Value::String(z_s.clone()));
        m.insert("do".to_owned(), Value::String(do_s.clone()));
        m.insert("auto".to_owned(), Value::Bool(auto));
        linki.push(Value::Object(m));
    }
    let mut wynik = Map::new();
    wynik.insert("wezly".to_owned(), Value::Array(wezly));
    wynik.insert("linki".to_owned(), Value::Array(linki));
    Ok(Value::Object(wynik))
}

fn liczba_we(num: &Number) -> Option<Value> {
    if let Some(i) = num.as_i64() {
        return Some(Value::from(i.max(0)));
    }
    if let Some(u) = num.as_u64() {
        return Some(Value::from(u));
    }
    let f = num.as_f64()?;
    if !f.is_finite() {
        return None;
    }
    if f <= 0.0 {
        return Some(Value::from(0));
    }
    let t = f.trunc();
    if t < 9_223_372_036_854_775_808.0 {
        Some(Value::from(t as i64))
    } else {
        Some(Value::from(t as u64))
    }
}

fn wczytaj_konfig(plik: &Path) -> Vec<Wpis> {
    let dane = czytaj_json(plik);
    wczytaj_z_danych(dane.as_ref())
}

fn wczytaj_z_danych(dane: Option<&Value>) -> Vec<Wpis> {
    let lista: Vec<&Value> = match dane {
        Some(Value::Object(mapa)) => match mapa.get("zrodla") {
            Some(Value::Array(elementy)) => elementy.iter().collect(),
            _ => dane.into_iter().collect(),
        },
        Some(Value::Array(elementy)) => elementy.iter().collect(),
        _ => return Vec::new(),
    };
    let mut wynik = Vec::new();
    let mut zajete = HashSet::new();
    for w in lista {
        let Some(obj) = w.as_object() else {
            continue;
        };
        let Some(graf_v) = obj.get("graf") else {
            continue;
        };
        if system::py_strip(&str_or_empty(Some(graf_v))).is_empty() {
            continue;
        }
        let Some(nazwa_v) = obj.get("nazwa") else {
            continue;
        };
        if system::py_strip(&str_or_empty(Some(nazwa_v))).is_empty() {
            continue;
        }
        let nazwa = przytnij(system::py_strip(&tekst_pythona(nazwa_v)), 60);
        let k_raw = str_or_empty(obj.get("klucz"));
        let k = if pasuje_klucz(&k_raw)
            && !zajete.contains(&k_raw)
            && k_raw != "jarvo"
            && k_raw != "zrodla"
        {
            k_raw
        } else {
            klucz(&nazwa, &zajete)
        };
        zajete.insert(k.clone());
        let nazwa_en = {
            let tekst = match obj.get("nazwa_en") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => nazwa.clone(),
            };
            przytnij(system::py_strip(&tekst), 60)
        };
        let notatka = adres(obj.get("notatka_url"));
        let widok_3d = {
            let a = adres(obj.get("widok_3d"));
            if a.is_empty() { start(&notatka) } else { a }
        };
        let graf_tekst = tekst_pythona(graf_v);
        let graf_p0 = system::pathlib(OsStr::new(&graf_tekst));
        let graf_rozwin = system::rozwin_dom_os(graf_p0.as_os_str());
        let graf = system::pathlib(graf_rozwin.as_os_str());
        let notatki = match obj.get("notatki") {
            Some(v) if !system::py_strip(&str_or_empty(Some(v))).is_empty() => {
                let tekst = tekst_pythona(v);
                let p0 = system::pathlib(OsStr::new(&tekst));
                let rozwin = system::rozwin_dom_os(p0.as_os_str());
                Some(system::pathlib(rozwin.as_os_str()))
            }
            _ => None,
        };
        let rozmowca = {
            let raw = str_or_empty(obj.get("rozmowca"));
            let tekst = system::py_strip(&raw);
            if pasuje_rozmowca(tekst) {
                Some(tekst.to_owned())
            } else {
                None
            }
        };
        let kategorie = kategorie(obj.get("kategorie"));
        wynik.push(Wpis {
            klucz: k,
            nazwa,
            nazwa_en,
            notatka_url: if notatka.contains("{id}") {
                notatka
            } else {
                String::new()
            },
            widok_3d,
            graf,
            notatki,
            rozmowca,
            kategorie,
        });
    }
    wynik
}

fn wpis_json(wpis: &Wpis) -> Value {
    let mut m = Map::new();
    m.insert("klucz".to_owned(), Value::String(wpis.klucz.clone()));
    m.insert("nazwa".to_owned(), Value::String(wpis.nazwa.clone()));
    m.insert("nazwa_en".to_owned(), Value::String(wpis.nazwa_en.clone()));
    m.insert("rodzaj".to_owned(), Value::String("plik".to_owned()));
    m.insert(
        "notatka_url".to_owned(),
        Value::String(wpis.notatka_url.clone()),
    );
    m.insert("widok_3d".to_owned(), Value::String(wpis.widok_3d.clone()));
    if wpis.notatki.is_some() {
        m.insert("tresc".to_owned(), Value::Bool(true));
    }
    if let Some(rozmowca) = &wpis.rozmowca {
        m.insert("rozmowca".to_owned(), Value::String(rozmowca.clone()));
    }
    if !wpis.kategorie.is_empty() {
        m.insert("kategorie".to_owned(), Value::Array(wpis.kategorie.clone()));
    }
    Value::Object(m)
}

fn mtime_ns(meta: &std::fs::Metadata) -> i128 {
    let Ok(czas) = meta.modified() else {
        return 0;
    };
    match czas.duration_since(UNIX_EPOCH) {
        Ok(d) => i128::from(d.as_secs()) * 1_000_000_000 + i128::from(d.subsec_nanos()),
        Err(e) => {
            let d = e.duration();
            -(i128::from(d.as_secs()) * 1_000_000_000 + i128::from(d.subsec_nanos()))
        }
    }
}

fn id_z_zapytania(query: Option<&str>) -> String {
    let mut id = String::new();
    if let Some(query) = query {
        for (klucz, wartosc) in url::form_urlencoded::parse(query.as_bytes()) {
            if klucz.as_ref() == "id" {
                id = wartosc.into_owned();
            }
        }
    }
    id
}

fn domyslny_404() -> Response {
    crate::odpowiedz_json(404, &serde_json::json!({"detail": "Not Found"}))
}

fn blad_wewnetrzny() -> Response {
    (StatusCode::INTERNAL_SERVER_ERROR, "Internal Server Error").into_response()
}

async fn odpowiedz_lista(zrodla: Arc<Zrodla>) -> Response {
    match spawn_blocking(move || zrodla.lista()).await {
        Ok(zrodla) => {
            let mut mapa = Map::new();
            mapa.insert("zrodla".to_owned(), Value::Array(zrodla));
            crate::odpowiedz_json(200, &Value::Object(mapa))
        }
        Err(_) => blad_wewnetrzny(),
    }
}

async fn odpowiedz_notatki(zrodla: Arc<Zrodla>, request: Request, klucz: String) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    let id = id_z_zapytania(request.uri().query());
    if !pasuje_klucz(&klucz) {
        return crate::blad(404, "brak", "Nie ma takiej notatki.", "No such note.");
    }
    match spawn_blocking(move || zrodla.notatka(&klucz, &id)).await {
        Ok(Some(notatka)) => crate::odpowiedz_json(200, &notatka),
        Ok(None) => crate::blad(404, "brak", "Nie ma takiej notatki.", "No such note."),
        Err(_) => blad_wewnetrzny(),
    }
}

async fn mozg_zrodla(State(zrodla): State<Arc<Zrodla>>, request: Request) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    odpowiedz_lista(zrodla).await
}

async fn mozg_graf(State(zrodla): State<Arc<Zrodla>>, request: Request) -> Response {
    let raw = request.uri().path().strip_prefix("/mozg/").unwrap_or("");
    let klucz = percent_decode_str(raw).decode_utf8_lossy().into_owned();
    if klucz.contains('/') {
        if let Some(prefix) = klucz.strip_suffix("/notatka")
            && !prefix.is_empty()
            && !prefix.contains('/')
        {
            let klucz_notatki = prefix.to_owned();
            return odpowiedz_notatki(zrodla, request, klucz_notatki).await;
        }
        return domyslny_404();
    }
    if klucz == "zrodla" {
        if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
            return odmowa;
        }
        return odpowiedz_lista(zrodla).await;
    }
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    if !pasuje_klucz(&klucz) {
        return crate::blad(404, "brak", "Nie ma takiego źródła.", "No such source.");
    }
    match spawn_blocking(move || zrodla.graf(&klucz)).await {
        Ok(Ok(Some(graf))) => crate::odpowiedz_json(200, graf.as_ref()),
        Ok(Ok(None)) => crate::blad(
            404,
            "brak",
            "Nie ma takiego źródła albo jego pliku.",
            "No such source or its file is missing.",
        ),
        Ok(Err(BladGradu::Zly)) => crate::blad(
            422,
            "zly_graf",
            "Plik grafu jest uszkodzony albo za duży.",
            "The graph file is broken or too large.",
        ),
        Ok(Err(BladGradu::Wewnetrzny)) | Err(_) => blad_wewnetrzny(),
    }
}

async fn mozg_notatka(State(zrodla): State<Arc<Zrodla>>, request: Request) -> Response {
    let raw = request
        .uri()
        .path()
        .strip_prefix("/mozg/")
        .and_then(|reszta| reszta.strip_suffix("/notatka"))
        .unwrap_or("");
    let klucz = percent_decode_str(raw).decode_utf8_lossy().into_owned();
    if klucz.contains('/') {
        return domyslny_404();
    }
    odpowiedz_notatki(zrodla, request, klucz).await
}

pub(crate) fn router(home: PathBuf) -> Router {
    let env_dir = std::env::var("JARVO_DATA_DIR").ok();
    let jarvo_dir = hq_hq_core::jarvo_dir(&home, env_dir.as_deref());
    let zrodla = Arc::new(Zrodla::nowe(
        jarvo_dir.join("konfig").join("mozg.json"),
    ));
    Router::new()
        .route("/mozg/zrodla", get(mozg_zrodla))
        .route("/mozg/{klucz}", get(mozg_graf))
        .route("/mozg/{klucz}/notatka", get(mozg_notatka))
        .with_state(zrodla)
}
