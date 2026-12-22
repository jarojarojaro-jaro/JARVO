//! Natywne wejście `nowe_wersje.py`: rutyna „Nowe wersje” bez modelu.
//!
//! Porównuje wersje przypięte w `vendor/natywne.yaml` i `infra/node/package.json` z wydaniami
//! w sieci, dopisuje jedno zlecenie do `missions/DLA-CLAUDE.md` i zapisuje stan w
//! `state/nowe-wersje.json`. Argumenty parsuje `jarvo_argumenty::parsuj_skrypt`, YAML
//! `jarvo_build::yaml`, katalogi `jarvo_rdzen::profiles__sciezki`, HTTP `fundament::siec`.
//! `prog` to `nowe_wersje.py`.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use chrono::Local;
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_build::yaml;
use jarvo_rdzen::Blad;
use jarvo_rdzen::Rodzaj;
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona, wartosc_cyfry};
use jarvo_rdzen::fundament::sciezka::{rodzic_pathlib, tekst_sciezki, zlacz};
use jarvo_rdzen::fundament::siec::{BladHttp, Klient};
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::otoczenie::Proces;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::profiles__sciezki;
use jarvo_rdzen::system;

const CFT_STABLE: &str = "https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions.json";
const NODE_INDEX: &str = "https://nodejs.org/dist/index.json";
const NPM: &str = "https://registry.npmjs.org/{}/latest";
const PO_CO: &str = "decyzja właściciela: nowe wersje bierzemy raz w tygodniu, bez testów porównawczych (sprawdził je producent); zostają automatyczne testy repo i sumy pobrań";
const Z_HERMESEM: [&str; 1] = ["playwright-core"];

const OPIS_CLI: &str =
    "Rutyna „Nowe wersje” bez modelu: nowsze wydania programów przypiętych w instalacji Jarva trafiają jako zlecenie do";

static GITHUB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://github\.com/([^/]+)/([^/]+)/releases/download/([^/]+)/").expect("wzorzec github")
});
static CFT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://storage\.googleapis\.com/chrome-for-testing-public/([\d.]+)/").expect("wzorzec cft")
});
static NODE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^https://nodejs\.org/dist/v([\d.]+)/").expect("wzorzec node"));
static SOURCEFORGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^https://downloads\.sourceforge\.net/project/").expect("wzorzec sourceforge"));
static RE_REPO_GITHUB: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^https://github\.com/([^/]+)/([^/]+?)/?$").expect("wzorzec repo"));
static RE_DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").expect("wzorzec cyfr"));
static RE_CYFRA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d").expect("wzorzec cyfry"));
static RE_BETA: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(r"alpha|beta|rc")
        .case_insensitive(true)
        .build()
        .expect("wzorzec beta")
});
static RE_TAG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\Av?\d+(?:\.\d+)+\z").expect("wzorzec tagu"));
static RE_OGON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" \(.*\)$").expect("wzorzec ogona"));

#[derive(Debug)]
struct BladNw {
    typ: String,
    tekst: String,
}

impl BladNw {
    fn nowy(typ: &str, tekst: impl Into<String>) -> Self {
        BladNw {
            typ: typ.to_owned(),
            tekst: tekst.into(),
        }
    }
}

impl From<Blad> for BladNw {
    fn from(blad: Blad) -> Self {
        BladNw {
            typ: nazwa_wyjatku_rdzenia(&blad),
            tekst: blad.to_string(),
        }
    }
}

fn wypisz_blad(blad: &BladNw) {
    let stderr = io::stderr();
    let mut out = stderr.lock();
    let _ = writeln!(
        out,
        "Traceback (most recent call last):\n  {}: {}",
        blad.typ, blad.tekst
    );
    let _ = out.flush();
}

fn wypisz_stdout(tekst: &str) {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn czytaj_tekst(p: &Path) -> Result<String, BladNw> {
    let p = system::pathlib(p.as_os_str());
    przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10).map_err(BladNw::from)
}

fn zapisz_jak_write_text(cel: &Path, tekst: &str) -> Result<(), BladNw> {
    let cel = system::pathlib(cel.as_os_str());
    #[cfg(windows)]
    let tekst = tekst.replace('\n', "\r\n");
    #[cfg(not(windows))]
    let tekst = tekst.to_owned();
    let mut plik = OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&cel)
        .map_err(|e| BladNw::from(Blad::systemu(e, &cel)))?;
    plik.write_all(tekst.as_bytes())
        .map_err(|e| BladNw::from(Blad::bez_sciezki(e)))?;
    plik.flush().map_err(|e| BladNw::from(Blad::bez_sciezki(e)))
}

fn parsuj_json(tekst: &str) -> Result<Value, BladNw> {
    if tekst.starts_with('\u{feff}') {
        return Err(BladNw::nowy(
            "JSONDecodeError",
            "Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)",
        ));
    }
    serde_json::from_str::<Value>(tekst).map_err(|e| {
        let pelny = e.to_string();
        let sufiks = format!(" at line {} column {}", e.line(), e.column());
        let komunikat = pelny.strip_suffix(&sufiks).unwrap_or(&pelny);
        BladNw::nowy(
            "JSONDecodeError",
            format!("{komunikat}: line {} column {} (char 0)", e.line(), e.column()),
        )
    })
}

fn parsuj_yaml(tekst: &str) -> Result<Value, BladNw> {
    yaml::parsuj(tekst).map_err(|e| BladNw::nowy("YAMLError", e.komunikat))
}

fn py_str(v: &Value) -> String {
    tekst_pythona(v)
}

fn jako_str_regex<'a>(v: &'a Value) -> Result<&'a str, BladNw> {
    match v {
        Value::String(s) => Ok(s),
        inne => Err(BladNw::nowy(
            "TypeError",
            format!(
                "expected string or bytes-like object, got '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

fn jako_mapa<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, BladNw> {
    match v {
        Value::Object(m) => Ok(m),
        inne => Err(BladNw::nowy(
            "AttributeError",
            format!("'{}' object has no attribute '{metoda}'", typ_pythona(inne)),
        )),
    }
}

fn pole_wymagane(m: &Map<String, Value>, klucz: &str) -> Result<Value, BladNw> {
    m.get(klucz)
        .cloned()
        .ok_or_else(|| BladNw::nowy("KeyError", system::repr_napisu(klucz)))
}

fn pole_indeks(v: &Value, klucz: &str) -> Result<Value, BladNw> {
    match v {
        Value::Object(m) => m
            .get(klucz)
            .cloned()
            .ok_or_else(|| BladNw::nowy("KeyError", system::repr_napisu(klucz))),
        Value::Array(_) => Err(BladNw::nowy(
            "TypeError",
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(BladNw::nowy(
            "TypeError",
            "string indices must be integers, not 'str'",
        )),
        inne => Err(BladNw::nowy(
            "TypeError",
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn iteruj(v: &Value) -> Result<Vec<Value>, BladNw> {
    match v {
        Value::Array(lista) => Ok(lista.clone()),
        Value::Object(mapa) => Ok(mapa.keys().map(|k| Value::String(k.clone())).collect()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        inne => Err(BladNw::nowy(
            "TypeError",
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn wymagane<'a>(v: &'a Option<String>, nazwa: &str) -> Result<&'a str, BladNw> {
    v.as_deref()
        .ok_or_else(|| BladNw::nowy("KeyError", system::repr_napisu(nazwa)))
}

fn czy_oserror(blad: &Blad) -> bool {
    match blad {
        Blad::System { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(
            rodzaj,
            Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety
        ),
        _ => false,
    }
}

fn liczby(tekst: &str) -> Vec<String> {
    RE_DIGITS
        .find_iter(tekst)
        .map(|m| {
            let mut cyfry = String::new();
            for c in m.as_str().chars() {
                if let Some(d) = wartosc_cyfry(c) {
                    cyfry.push(char::from_digit(d, 10).unwrap_or('0'));
                }
            }
            let bez = cyfry.trim_start_matches('0');
            if bez.is_empty() {
                "0".to_owned()
            } else {
                bez.to_owned()
            }
        })
        .collect()
}

fn wersja(tekst: &str) -> Vec<String> {
    let mut lista = liczby(tekst);
    if tekst.starts_with("autobuild-") {
        lista.truncate(2);
    }
    lista
}

fn porownaj_liczbe(a: &str, b: &str) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn porownaj_wersje(a: &[String], b: &[String]) -> Ordering {
    for (x, y) in a.iter().zip(b.iter()) {
        let wynik = porownaj_liczbe(x, y);
        if wynik != Ordering::Equal {
            return wynik;
        }
    }
    a.len().cmp(&b.len())
}

fn wersja_wieksza(a: &[String], b: &[String]) -> bool {
    porownaj_wersje(a, b) == Ordering::Greater
}

fn przedrostek(tag: &str) -> String {
    match RE_CYFRA.find(tag) {
        Some(m) => tag[..m.start()].to_owned(),
        None => tag.to_owned(),
    }
}

#[derive(Debug, Clone)]
struct Przypiete {
    nazwa: String,
    pin: String,
    rodzaj: String,
    owner: Option<String>,
    repo: Option<String>,
    tag: Option<String>,
    pakiet: Option<String>,
    plik: String,
}

fn przypiete(repo: &Path) -> Result<Vec<Przypiete>, BladNw> {
    let manifest = zlacz(repo, "vendor/natywne.yaml");
    let tekst = czytaj_tekst(&manifest)?;
    let dane_val = parsuj_yaml(&tekst)?;
    let dane = match &dane_val {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(BladNw::nowy(
                "AttributeError",
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            ));
        }
    };
    let zrodla_p = zlacz(repo, "vendor/zrodla.yaml");
    let mut zrodla: Map<String, Value> = Map::new();
    match przenosne::czytaj_tekst(&system::pathlib(zrodla_p.as_os_str()), Kodowanie::Utf8, 10) {
        Ok(tekst) => {
            let val = parsuj_yaml(&tekst)?;
            let wartosc = if prawdziwa(&val) {
                val
            } else {
                Value::Object(Map::new())
            };
            let mapa = jako_mapa(&wartosc, "get")?;
            let zr = mapa.get("zrodla").cloned().unwrap_or(Value::Null);
            if prawdziwa(&zr) {
                zrodla = jako_mapa(&zr, "get")?.clone();
            }
        }
        Err(blad) if czy_oserror(&blad) => {}
        Err(blad) => return Err(BladNw::from(blad)),
    }

    let mut wynik: Vec<Przypiete> = Vec::new();
    let h_val = dane.get("hermes").cloned().unwrap_or(Value::Null);
    let h = if prawdziwa(&h_val) {
        Some(jako_mapa(&h_val, "get")?)
    } else {
        None
    };
    let h_repo = match h {
        Some(mapa) => mapa
            .get("repo")
            .cloned()
            .unwrap_or(Value::String(String::new())),
        None => Value::String(String::new()),
    };
    let h_repo_tekst = py_str(&h_repo);
    let h_tag = match h {
        Some(mapa) => mapa.get("tag").cloned().unwrap_or(Value::Null),
        None => Value::Null,
    };
    if let Some(caps) = RE_REPO_GITHUB.captures(&h_repo_tekst)
        && prawdziwa(&h_tag)
    {
        let tag = py_str(&h_tag);
        wynik.push(Przypiete {
            nazwa: "hermes".to_owned(),
            pin: tag.clone(),
            rodzaj: "github".to_owned(),
            owner: Some(caps[1].to_owned()),
            repo: Some(caps[2].to_owned()),
            tag: Some(tag),
            pakiet: None,
            plik: "vendor/natywne.yaml (hermes)".to_owned(),
        });
    }

    let narz_val = dane.get("narzedzia").cloned().unwrap_or(Value::Null);
    if prawdziwa(&narz_val) {
        let narz = jako_mapa(&narz_val, "items")?;
        for (nazwa, w_val) in narz {
            let w = jako_mapa(w_val, "get")?;
            let pliki_val = w.get("pliki").cloned().unwrap_or(Value::Null);
            let mut urls: Vec<Value> = Vec::new();
            if prawdziwa(&pliki_val) {
                let pliki = jako_mapa(&pliki_val, "values")?;
                for p in pliki.values() {
                    if let Value::Object(pm) = p
                        && let Some(url) = pm.get("url")
                        && prawdziwa(url)
                    {
                        urls.push(url.clone());
                    }
                }
            }
            if urls.is_empty() {
                continue;
            }
            let u = jako_str_regex(&urls[0])?;
            if let Some(caps) = GITHUB.captures(u) {
                let tag = caps[3].to_owned();
                let pin = w
                    .get("wersja")
                    .map(py_str)
                    .unwrap_or_else(|| tag.clone());
                wynik.push(Przypiete {
                    nazwa: nazwa.clone(),
                    pin,
                    rodzaj: "github".to_owned(),
                    owner: Some(caps[1].to_owned()),
                    repo: Some(caps[2].to_owned()),
                    tag: Some(tag),
                    pakiet: None,
                    plik: "vendor/natywne.yaml".to_owned(),
                });
            } else if let Some(caps) = CFT.captures(u) {
                wynik.push(Przypiete {
                    nazwa: nazwa.clone(),
                    pin: caps[1].to_owned(),
                    rodzaj: "chrome".to_owned(),
                    owner: None,
                    repo: None,
                    tag: None,
                    pakiet: None,
                    plik: "vendor/natywne.yaml".to_owned(),
                });
            } else if let Some(caps) = NODE.captures(u) {
                wynik.push(Przypiete {
                    nazwa: nazwa.clone(),
                    pin: caps[1].to_owned(),
                    rodzaj: "node".to_owned(),
                    owner: None,
                    repo: None,
                    tag: None,
                    pakiet: None,
                    plik: "vendor/natywne.yaml".to_owned(),
                });
            } else if SOURCEFORGE.is_match(u) {
                let zrodlo_val = w.get("zrodlo").cloned().unwrap_or(Value::Null);
                let zrodlo_klucz = py_str(&zrodlo_val);
                let wpis = zrodla.get(&zrodlo_klucz).cloned().unwrap_or(Value::Null);
                let repo_val = if prawdziwa(&wpis) {
                    let wpis_mapa = jako_mapa(&wpis, "get")?;
                    wpis_mapa
                        .get("repo")
                        .cloned()
                        .unwrap_or(Value::String(String::new()))
                } else {
                    Value::String(String::new())
                };
                let repo_tekst = py_str(&repo_val);
                if let Some(caps) = RE_REPO_GITHUB.captures(&repo_tekst) {
                    let pin = w.get("wersja").map(py_str).unwrap_or_default();
                    wynik.push(Przypiete {
                        nazwa: nazwa.clone(),
                        pin,
                        rodzaj: "tagi".to_owned(),
                        owner: Some(caps[1].to_owned()),
                        repo: Some(caps[2].to_owned()),
                        tag: None,
                        pakiet: None,
                        plik: "vendor/natywne.yaml".to_owned(),
                    });
                }
            }
        }
    }

    let pakiet_p = zlacz(repo, "infra/node/package.json");
    if pakiet_p.is_file() {
        let tekst = czytaj_tekst(&pakiet_p)?;
        let val = parsuj_json(&tekst)?;
        let mapa = jako_mapa(&val, "get")?;
        let deps_val = mapa.get("dependencies").cloned().unwrap_or(Value::Null);
        if prawdziwa(&deps_val) {
            let deps = jako_mapa(&deps_val, "items")?;
            for (nazwa, pin_val) in deps {
                if Z_HERMESEM.contains(&nazwa.as_str()) {
                    continue;
                }
                wynik.push(Przypiete {
                    nazwa: format!("npm {nazwa}"),
                    pin: py_str(pin_val),
                    rodzaj: "npm".to_owned(),
                    owner: None,
                    repo: None,
                    tag: None,
                    pakiet: Some(nazwa.clone()),
                    plik: "infra/node/package.json".to_owned(),
                });
            }
        }
    }
    Ok(wynik)
}

fn pobierz_json(url: &str) -> Result<Value, BladNw> {
    let klient = Klient::z_limitem(Duration::from_secs(20))
        .map_err(|e| BladNw::nowy("URLError", format!("<urlopen error {e}>")))?;
    let naglowki = [("Accept".to_owned(), "application/json".to_owned())];
    let odp = klient
        .pobierz(url, "jarvo-nowe-wersje", &naglowki, 0)
        .map_err(|e| match e {
            BladHttp::Status(kod) => BladNw::nowy("HTTPError", format!("HTTP Error {kod}")),
            BladHttp::Transport(tekst) => {
                BladNw::nowy("URLError", format!("<urlopen error {tekst}>"))
            }
        })?;
    let mut dane = Vec::new();
    odp.into_reader()
        .read_to_end(&mut dane)
        .map_err(|e| BladNw::nowy("URLError", format!("<urlopen error {e}>")))?;
    serde_json::from_slice::<Value>(&dane)
        .map_err(|e| BladNw::nowy("JSONDecodeError", e.to_string()))
}

fn najnowsza(
    p: &Przypiete,
    pobierz: &mut dyn FnMut(&str) -> Result<Value, BladNw>,
    cache: &mut HashMap<String, Value>,
) -> Result<Option<(String, String)>, BladNw> {
    if p.rodzaj == "github" {
        let owner = wymagane(&p.owner, "owner")?;
        let repo = wymagane(&p.repo, "repo")?;
        let klucz = format!("{owner}/{repo}");
        if !cache.contains_key(&klucz) {
            let odp = pobierz(&format!(
                "https://api.github.com/repos/{klucz}/releases?per_page=40"
            ))?;
            cache.insert(klucz.clone(), odp);
        }
        let odpowiedz = cache.get(&klucz).cloned().unwrap_or(Value::Null);
        let tag_p = wymagane(&p.tag, "tag")?;
        let pref = przedrostek(tag_p);
        let beta = RE_BETA.is_match(tag_p);
        let mut tagi: Vec<Map<String, Value>> = Vec::new();
        for r in iteruj(&odpowiedz)? {
            let r_mapa = match r {
                Value::Object(mapa) => mapa,
                _ => continue,
            };
            if prawdziwa(r_mapa.get("draft").unwrap_or(&Value::Null)) {
                continue;
            }
            if !beta && prawdziwa(r_mapa.get("prerelease").unwrap_or(&Value::Null)) {
                continue;
            }
            let tag_name = match r_mapa.get("tag_name") {
                None => String::new(),
                Some(Value::String(s)) => s.clone(),
                Some(inne) => {
                    return Err(BladNw::nowy(
                        "TypeError",
                        format!(
                            "expected string or bytes-like object, got '{}'",
                            typ_pythona(inne)
                        ),
                    ));
                }
            };
            if przedrostek(&tag_name) != pref {
                continue;
            }
            if wersja(&tag_name).is_empty() {
                continue;
            }
            tagi.push(r_mapa);
        }
        if pref == "autobuild-" && !tagi.is_empty() {
            let mut biezacy: Option<Vec<String>> = None;
            for r in &tagi {
                let t = pole_wymagane(r, "tag_name")?;
                let t_tekst = jako_str_regex(&t)?;
                let w = wersja(t_tekst);
                if biezacy
                    .as_ref()
                    .map_or(true, |b| porownaj_wersje(&w, b) == Ordering::Greater)
                {
                    biezacy = Some(w);
                }
            }
            let biezacy = biezacy.unwrap_or_default();
            let mut przefiltrowane: Vec<Map<String, Value>> = Vec::new();
            for r in tagi {
                let t = pole_wymagane(&r, "tag_name")?;
                let t_tekst = jako_str_regex(&t)?;
                if porownaj_wersje(&wersja(t_tekst), &biezacy) == Ordering::Less {
                    przefiltrowane.push(r);
                }
            }
            tagi = przefiltrowane;
        }
        if tagi.is_empty() {
            return Ok(None);
        }
        let mut top_idx = 0usize;
        let mut top_klucz = {
            let t = pole_wymagane(&tagi[0], "tag_name")?;
            let t_tekst = jako_str_regex(&t)?;
            (wersja(t_tekst), liczby(t_tekst))
        };
        for (idx, r) in tagi.iter().enumerate().skip(1) {
            let t = pole_wymagane(r, "tag_name")?;
            let t_tekst = jako_str_regex(&t)?;
            let klucz = (wersja(t_tekst), liczby(t_tekst));
            let wynik = porownaj_wersje(&klucz.0, &top_klucz.0)
                .then_with(|| porownaj_wersje(&klucz.1, &top_klucz.1));
            if wynik == Ordering::Greater {
                top_idx = idx;
                top_klucz = klucz;
            }
        }
        let top = &tagi[top_idx];
        let top_tag_val = pole_wymagane(top, "tag_name")?;
        let top_tag = jako_str_regex(&top_tag_val)?.to_owned();
        if wersja_wieksza(&wersja(&top_tag), &wersja(tag_p)) {
            let html_val = top.get("html_url").cloned().unwrap_or(Value::Null);
            let url = if prawdziwa(&html_val) {
                py_str(&html_val)
            } else {
                format!("https://github.com/{klucz}/releases/tag/{top_tag}")
            };
            return Ok(Some((top_tag, url)));
        }
        return Ok(None);
    }
    if p.rodzaj == "tagi" {
        let owner = wymagane(&p.owner, "owner")?;
        let repo = wymagane(&p.repo, "repo")?;
        let klucz = format!("{owner}/{repo}");
        let odpowiedz = pobierz(&format!(
            "https://api.github.com/repos/{klucz}/tags?per_page=30"
        ))?;
        let mut tagi: Vec<String> = Vec::new();
        for t in iteruj(&odpowiedz)? {
            let Some(t_mapa) = t.as_object() else {
                continue;
            };
            let nazwa_val = t_mapa
                .get("name")
                .cloned()
                .unwrap_or(Value::String(String::new()));
            let nazwa = py_str(&nazwa_val);
            if RE_TAG.is_match(&nazwa) {
                tagi.push(nazwa);
            }
        }
        let top = if tagi.is_empty() {
            String::new()
        } else {
            let mut best_idx = 0usize;
            let mut best = wersja(&tagi[0]);
            for (idx, t) in tagi.iter().enumerate().skip(1) {
                let w = wersja(t);
                if porownaj_wersje(&w, &best) == Ordering::Greater {
                    best = w;
                    best_idx = idx;
                }
            }
            tagi[best_idx].clone()
        };
        if !top.is_empty() && wersja_wieksza(&wersja(&top), &wersja(&p.pin)) {
            return Ok(Some((
                top.clone(),
                format!("https://github.com/{klucz}/tree/{top}"),
            )));
        }
        return Ok(None);
    }
    if p.rodzaj == "chrome" {
        if !cache.contains_key("cft") {
            let val = pobierz(CFT_STABLE)?;
            cache.insert("cft".to_owned(), val);
        }
        let cft = cache.get("cft").cloned().unwrap_or(Value::Null);
        let channels = pole_indeks(&cft, "channels")?;
        let stable = pole_indeks(&channels, "Stable")?;
        let version = pole_indeks(&stable, "version")?;
        let stabilna = jako_str_regex(&version)?.to_owned();
        if wersja_wieksza(&wersja(&stabilna), &wersja(&p.pin)) {
            return Ok(Some((
                stabilna,
                "https://googlechromelabs.github.io/chrome-for-testing/".to_owned(),
            )));
        }
        return Ok(None);
    }
    if p.rodzaj == "node" {
        if !cache.contains_key("node") {
            let val = pobierz(NODE_INDEX)?;
            cache.insert("node".to_owned(), val);
        }
        let dane = cache.get("node").cloned().unwrap_or(Value::Null);
        let pin_wersja = wersja(&p.pin);
        let glowna = pin_wersja
            .first()
            .cloned()
            .ok_or_else(|| BladNw::nowy("IndexError", "tuple index out of range"))?;
        let mut ta_linia: Vec<String> = Vec::new();
        for r in iteruj(&dane)? {
            let r_mapa = match r {
                Value::Object(mapa) => mapa,
                inne => {
                    return Err(BladNw::nowy(
                        "TypeError",
                        format!("'{}' object is not subscriptable", typ_pythona(&inne)),
                    ));
                }
            };
            let version_val = pole_wymagane(&r_mapa, "version")?;
            let version = jako_str_regex(&version_val)?.to_owned();
            let w = wersja(&version);
            if w.first() == Some(&glowna) {
                ta_linia.push(version.trim_start_matches('v').to_owned());
            }
        }
        let top = if ta_linia.is_empty() {
            p.pin.clone()
        } else {
            let mut best_idx = 0usize;
            let mut best = wersja(&ta_linia[0]);
            for (idx, t) in ta_linia.iter().enumerate().skip(1) {
                let w = wersja(t);
                if porownaj_wersje(&w, &best) == Ordering::Greater {
                    best = w;
                    best_idx = idx;
                }
            }
            ta_linia[best_idx].clone()
        };
        if wersja_wieksza(&wersja(&top), &wersja(&p.pin)) {
            return Ok(Some((
                top.clone(),
                format!("https://nodejs.org/en/blog/release/v{top}"),
            )));
        }
        return Ok(None);
    }
    if p.rodzaj == "npm" {
        let pakiet = wymagane(&p.pakiet, "pakiet")?;
        let url = NPM.replace("{}", &pakiet.replace('/', "%2f"));
        let odpowiedz = pobierz(&url)?;
        let wersja_val = pole_indeks(&odpowiedz, "version")?;
        let nowa = py_str(&wersja_val);
        if wersja_wieksza(&wersja(&nowa), &wersja(&p.pin)) {
            return Ok(Some((
                nowa.clone(),
                format!("https://www.npmjs.com/package/{pakiet}/v/{nowa}"),
            )));
        }
        return Ok(None);
    }
    Ok(None)
}

enum Zgloszone {
    Mapa(Vec<(String, Value)>),
    Inne(Value),
}

impl Zgloszone {
    fn z_wartosci(v: Option<&Value>) -> Self {
        match v {
            None => Zgloszone::Mapa(Vec::new()),
            Some(Value::Object(mapa)) => {
                Zgloszone::Mapa(mapa.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
            }
            Some(inne) => Zgloszone::Inne(inne.clone()),
        }
    }

    fn get(&self, klucz: &str) -> Result<Option<&Value>, BladNw> {
        match self {
            Zgloszone::Mapa(wpisy) => Ok(wpisy
                .iter()
                .find(|(k, _)| k.as_str() == klucz)
                .map(|(_, v)| v)),
            Zgloszone::Inne(inne) => Err(BladNw::nowy(
                "AttributeError",
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            )),
        }
    }

    fn pop(&mut self, klucz: &str) -> Result<(), BladNw> {
        match self {
            Zgloszone::Mapa(wpisy) => {
                if let Some(idx) = wpisy.iter().position(|(k, _)| k.as_str() == klucz) {
                    wpisy.remove(idx);
                }
                Ok(())
            }
            Zgloszone::Inne(inne) => Err(BladNw::nowy(
                "AttributeError",
                format!("'{}' object has no attribute 'pop'", typ_pythona(inne)),
            )),
        }
    }

    fn set(&mut self, klucz: String, wartosc: Value) -> Result<(), BladNw> {
        match self {
            Zgloszone::Mapa(wpisy) => {
                if let Some((_, stara)) = wpisy.iter_mut().find(|(k, _)| k.as_str() == klucz.as_str()) {
                    *stara = wartosc;
                } else {
                    wpisy.push((klucz, wartosc));
                }
                Ok(())
            }
            Zgloszone::Inne(inne) => Err(BladNw::nowy(
                "TypeError",
                format!("'{}' object does not support item assignment", typ_pythona(inne)),
            )),
        }
    }

    fn into_value(self) -> Value {
        match self {
            Zgloszone::Mapa(wpisy) => {
                let mut mapa = Map::new();
                for (k, v) in wpisy {
                    mapa.insert(k, v);
                }
                Value::Object(mapa)
            }
            Zgloszone::Inne(v) => v,
        }
    }
}

fn sprawdz(
    repo: &Path,
    stan_plik: &Path,
    zlecenia: &Path,
    dzis: chrono::NaiveDate,
) -> Result<Vec<String>, BladNw> {
    if !zlecenia.is_file() {
        return Ok(Vec::new());
    }
    let stan_val: Option<Value> = match przenosne::czytaj_tekst(
        &system::pathlib(stan_plik.as_os_str()),
        Kodowanie::Utf8,
        10,
    ) {
        Ok(tekst) => match parsuj_json(&tekst) {
            Ok(v) => Some(v),
            Err(_) => None,
        },
        Err(_) => None,
    };
    let stan = match stan_val {
        None => Map::new(),
        Some(Value::Object(mapa)) => mapa,
        Some(inne) => {
            return Err(BladNw::nowy(
                "AttributeError",
                format!("'{}' object has no attribute 'get'", typ_pythona(&inne)),
            ));
        }
    };
    let mut zgloszone = Zgloszone::z_wartosci(stan.get("zgloszone"));
    let mut bledy: Vec<(String, String)> = Vec::new();
    let mut nowe: Vec<String> = Vec::new();
    let mut cache: HashMap<String, Value> = HashMap::new();
    let mut pobierz = pobierz_json;
    for p in przypiete(repo)? {
        let wynik = najnowsza(&p, &mut pobierz, &mut cache);
        match wynik {
            Err(e) => {
                let skrocony: String = e.tekst.chars().take(120).collect();
                let wpis = format!("{}: {skrocony}", e.typ);
                if let Some((_, stara)) = bledy.iter_mut().find(|(k, _)| k.as_str() == p.nazwa.as_str()) {
                    *stara = wpis;
                } else {
                    bledy.push((p.nazwa.clone(), wpis));
                }
            }
            Ok(None) => {
                zgloszone.pop(&p.nazwa)?;
            }
            Ok(Some((wersja, url))) => {
                let juz_zgloszone = matches!(
                    zgloszone.get(&p.nazwa)?,
                    Some(Value::String(stara)) if stara.as_str() == wersja.as_str()
                );
                if juz_zgloszone {
                    continue;
                }
                zgloszone.set(p.nazwa.clone(), Value::String(wersja.clone()))?;
                nowe.push(format!(
                    "{} {} → {} ({}; {})",
                    p.nazwa, p.pin, wersja, url, p.plik
                ));
            }
        }
    }
    if !nowe.is_empty() {
        let krotko = nowe
            .iter()
            .map(|n| RE_OGON.replace_all(n, "").into_owned())
            .collect::<Vec<_>>()
            .join(", ");
        let wiersz = format!(
            "- [ ] {} · nowe wersje ({}): {} · {} · {}",
            dzis.format("%Y-%m-%d"),
            nowe.len(),
            krotko,
            PO_CO,
            tekst_sciezki(stan_plik)
        );
        let stary = czytaj_tekst(zlecenia)?;
        let nowy = format!("{}\n{wiersz}\n", stary.trim_end_matches('\n'));
        zapisz_jak_write_text(zlecenia, &nowy)?;
    }
    let rodzic = rodzic_pathlib(stan_plik);
    fs::create_dir_all(&rodzic).map_err(|e| BladNw::from(Blad::systemu(e, &rodzic)))?;
    let mut stan_out = Map::new();
    stan_out.insert(
        "sprawdzone".to_owned(),
        Value::String(
            Local::now()
                .naive_local()
                .format("%Y-%m-%dT%H:%M:%S")
                .to_string(),
        ),
    );
    stan_out.insert("zgloszone".to_owned(), zgloszone.into_value());
    stan_out.insert(
        "ostatnio_nowe".to_owned(),
        Value::Array(nowe.iter().map(|s| Value::String(s.clone())).collect()),
    );
    let mut bledy_mapa = Map::new();
    for (k, v) in bledy {
        bledy_mapa.insert(k, Value::String(v));
    }
    stan_out.insert("bledy".to_owned(), Value::Object(bledy_mapa));
    let tekst = dumps(&Value::Object(stan_out), false, false, Some(1));
    zapisz_jak_write_text(stan_plik, &tekst)?;
    Ok(nowe)
}

fn domyslny_korzen() -> PathBuf {
    if let Some(v) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        return system::pathlib(&v);
    }
    if let Ok(exe) = std::env::current_exe() {
        for przodek in exe.ancestors().skip(1) {
            if przodek.join("vendor").join("natywne.yaml").is_file()
                || przodek
                    .join("profiles")
                    .join("jarvo")
                    .join("scripts")
                    .join("nowe_wersje.py")
                    .is_file()
            {
                return system::pathlib(przodek.as_os_str());
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for przodek in cwd.ancestors() {
            if przodek.join("vendor").join("natywne.yaml").is_file() {
                return system::pathlib(przodek.as_os_str());
            }
        }
        return system::pathlib(cwd.as_os_str());
    }
    PathBuf::from(".")
}

fn repo_z_pola(pola: &Map<String, Value>) -> PathBuf {
    match pola.get("repo") {
        Some(Value::String(s)) if !s.is_empty() => system::pathlib(OsStr::new(s)),
        Some(Value::String(_)) => domyslny_korzen(),
        None | Some(Value::Null) => {
            if let Some(env) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
                system::pathlib(&env)
            } else {
                domyslny_korzen()
            }
        }
        Some(inne) => system::pathlib(OsStr::new(&py_str(inne))),
    }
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

fn schemat() -> Value {
    json!({
        "skrypt": true,
        "prog": "nowe_wersje.py",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [{
            "tytul": "options",
            "akcje": [
                akcja_pomocy(),
                {
                    "flagi": ["--repo"],
                    "dest": "repo",
                    "nargs": null,
                    "metavar": null,
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": "kod bieżącej instalacji (JARVO_REPO)",
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "str",
                    "domyslna": null
                },
                {
                    "flagi": ["--pokaz"],
                    "dest": "pokaz",
                    "nargs": "0",
                    "metavar": null,
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": "wypisz dopisane zlecenia (ręcznie; cron zostaje cichy)",
                    "dzieci": [],
                    "akcja": "_StoreTrueAction",
                    "typ": "str",
                    "domyslna": false
                }
            ]
        }]
    })
}

fn uruchom_pola(pola: &Map<String, Value>) -> Result<i32, BladNw> {
    let repo = repo_z_pola(pola);
    let manifest = zlacz(&repo, "vendor/natywne.yaml");
    if !manifest.is_file() {
        return Ok(0);
    }
    let zlecenia = zlacz(
        &profiles__sciezki::misje(&Proces).map_err(BladNw::from)?,
        "DLA-CLAUDE.md",
    );
    let stan_plik = zlacz(
        &profiles__sciezki::stan(&Proces).map_err(BladNw::from)?,
        "nowe-wersje.json",
    );
    let dzis = Local::now().date_naive();
    let nowe = sprawdz(&repo, &stan_plik, &zlecenia, dzis)?;
    let pokaz = pola.get("pokaz").is_some_and(prawdziwa);
    if pokaz {
        let tekst = if !nowe.is_empty() {
            nowe.join("\n")
        } else if zlecenia.is_file() {
            "nic nowego".to_owned()
        } else {
            format!(
                "bez pliku zleceń ({}) rutyna nie sprawdza: nowe wersje przynosi `jarvo update`",
                tekst_sciezki(&zlecenia)
            )
        };
        wypisz_stdout(&format!("{tekst}\n"));
    }
    Ok(0)
}

/// Uruchamia `nowe_wersje.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let schemat = schemat();
    let pola = match parsuj_skrypt(&schemat, argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_blad(&BladNw::from(blad));
            return 1;
        }
    };
    match uruchom_pola(&pola) {
        Ok(kod) => kod,
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
