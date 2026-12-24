//! Szybki model planu `zadanie`: ci sami dostawcy, których ma wykonawca `task` telefonu (docs/MOBILE.md): lista
//! `<dane>/jarvo/konfig/telefon-wykonawcy.json`, a po niej dostawca głównego modelu profilu.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use jarvo_fundament::json::dumps;
use jarvo_fundament::siec;
use jarvo_logika_instalacji::stan::z_yaml;
use jarvo_logika_instalacji::telefon::{DOSTAWCY_WYKONAWCY, WYKONAWCA};
use serde_json::{Map, Value, json};
use url::Url;

use super::ekran::Env;

/// Jedno pytanie, od wysłania do końca odpowiedzi.
const CZAS_PYTANIA: Duration = Duration::from_secs(30);
/// Pierwszy znak odpowiedzi, gdy może odpowiedzieć inny dostawca.
const PIERWSZY_ZNAK: f64 = 1.5;
/// Tyle odpoczywa dostawca, który odmówił albo milczał.
const ODPOCZYNEK: Duration = Duration::from_secs(20);
const MAKS_TOKENOW: u64 = 700;

struct Dostawca {
    nazwa: String,
    adres: Url,
    model: String,
    klucz: String,
    dodatki: Map<String, Value>,
    pierwszy_znak: Duration,
    agent: ureq::Agent,
}

pub(crate) struct Model {
    dostawcy: Vec<Dostawca>,
    pub(crate) pytania: u32,
    pub(crate) czas: Duration,
    /// Znaki myślenia w odpowiedziach: dostawca bywa głuchy na pole, które je wyłącza, i nie zgłasza tego błędem.
    pub(crate) myslenie: usize,
}

static ODPOCZYWAJA: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Zmienna otoczenia Hermesa albo wiersz `NAZWA=wartość` pliku z `key_file`.
fn klucz(env: &Env, nazwa: &str, plik: Option<&str>) -> Option<String> {
    let z_otoczenia = env
        .get(nazwa)
        .map(str::trim)
        .filter(|v| !v.is_empty() && !v.starts_with("${"));
    if let Some(v) = z_otoczenia {
        return Some(v.to_owned());
    }
    let sciezka = plik.filter(|p| !p.is_empty())?;
    let sciezka = match sciezka.strip_prefix("~/") {
        Some(reszta) => jarvo_fundament::system::dom().ok()?.join(reszta),
        None => PathBuf::from(sciezka),
    };
    let tekst = std::fs::read_to_string(sciezka).ok()?;
    tekst.lines().rev().find_map(|linia| {
        let linia = linia.trim();
        let (lewa, prawa) = linia.strip_prefix("export ").unwrap_or(linia).split_once('=')?;
        let wartosc = prawa.trim().trim_matches(['"', '\'']);
        (lewa.trim() == nazwa && !wartosc.is_empty()).then(|| wartosc.to_owned())
    })
}

/// Wpisy dostawców (url, model, key_env, key_file, extra, first_s) w kolejności pytania.
fn wpisy(env: &Env) -> Vec<Value> {
    let lista = jarvo_fundament::sciezki::uklad(env)
        .ok()
        .map(|u| DOSTAWCY_WYKONAWCY.iter().fold(u.dane, |p, c| p.join(c)));
    let mut wpisy: Vec<Value> = lista
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    if let Some(profil) = env.get("HERMES_HOME").filter(|h| !h.is_empty()) {
        let cfg = Path::new(profil).join("config.yaml");
        let pole = |k| z_yaml(&cfg, "model", k).unwrap_or_default();
        let (dostawca, model) = (pole("provider"), pole("default"));
        if let Some((_, url, klucz)) = WYKONAWCA.iter().find(|(nazwa, _, _)| *nazwa == dostawca)
            && !model.is_empty()
        {
            wpisy.push(json!({
                "url": url, "model": model, "key_env": klucz, "extra": {"reasoning_effort": "off"}
            }));
        }
    }
    wpisy
}

impl Model {
    /// Dostawcy, którzy mają adres, model i klucz; `Err` mówi, czego brakuje, bez wartości z pliku.
    pub(crate) fn nowy(env: &Env) -> Result<Self, String> {
        let klient = siec::Klient::instalator_z_limitem(CZAS_PYTANIA).map_err(|e| e.to_string())?;
        let mut dostawcy = Vec::new();
        for w in wpisy(env) {
            let pole = |k: &str| w.get(k).and_then(Value::as_str).unwrap_or("").trim();
            let Ok(adres) = Url::parse(&format!("{}/chat/completions", pole("url").trim_end_matches('/'))) else {
                continue;
            };
            let Some(klucz) = klucz(env, pole("key_env"), w.get("key_file").and_then(Value::as_str)) else {
                continue;
            };
            let Ok(agent) = klient.agent(&adres) else {
                continue;
            };
            if pole("model").is_empty() {
                continue;
            }
            let znak = w.get("first_s").and_then(Value::as_f64).unwrap_or(PIERWSZY_ZNAK);
            dostawcy.push(Dostawca {
                nazwa: adres.host_str().unwrap_or("").to_owned(),
                model: pole("model").to_owned(),
                klucz,
                dodatki: w.get("extra").and_then(Value::as_object).cloned().unwrap_or_default(),
                pierwszy_znak: Duration::from_secs_f64(znak.clamp(0.1, CZAS_PYTANIA.as_secs_f64())),
                agent,
                adres,
            });
        }
        if dostawcy.is_empty() {
            return Err("Jarvo nie ma szybkiego modelu do planu (dostawcy jak dla `task` telefonu)".to_owned());
        }
        Ok(Self {
            dostawcy,
            pytania: 0,
            czas: Duration::ZERO,
            myslenie: 0,
        })
    }

    /// Odpowiedź pierwszego dostawcy, który ją da przed `koniec`. Kto odmówił albo milczał, odpoczywa, a pytanie od
    /// razu idzie do następnego; ostatni nie ma limitu pierwszego znaku.
    pub(crate) fn zapytaj(&mut self, system: &str, tresc: &str, koniec: Instant) -> Result<String, String> {
        let start = Instant::now();
        self.pytania += 1;
        let wynik = self.zapytaj_po_kolei(system, tresc, koniec.min(start + CZAS_PYTANIA));
        self.czas += start.elapsed();
        let (tekst, myslenie) = wynik?;
        self.myslenie += myslenie;
        Ok(tekst)
    }

    fn zapytaj_po_kolei(&self, system: &str, tresc: &str, koniec: Instant) -> Result<(String, usize), String> {
        let znacznik = |d: &Dostawca| format!("{} {}", d.adres, d.model);
        let mut kolej: Vec<&Dostawca> = {
            let odpoczywaja = ODPOCZYWAJA.lock().unwrap_or_else(|e| e.into_inner());
            let teraz = Instant::now();
            self.dostawcy
                .iter()
                .filter(|d| odpoczywaja.get(&znacznik(d)).is_none_or(|t| *t <= teraz))
                .collect()
        };
        if kolej.is_empty() {
            kolej = self.dostawcy.iter().collect();
        }
        let mut powody = Vec::new();
        for (i, d) in kolej.iter().enumerate() {
            let znak = (i + 1 < kolej.len()).then_some(d.pierwszy_znak);
            let wynik = d.zapytaj(system, tresc, znak, koniec);
            match wynik {
                Ok(t) => return Ok(t),
                Err(powod) => powody.push(format!("{}: {}", d.nazwa, powod.replace(&d.klucz, "***"))),
            }
            if Instant::now() >= koniec {
                break;
            }
            ODPOCZYWAJA
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(znacznik(d), Instant::now() + ODPOCZYNEK);
        }
        Err(format!("szybki model nie odpowiedział ({})", powody.join("; ")))
    }
}

/// Kawałek odpowiedzi: treść i liczba znaków myślenia.
type Kawalek = (String, usize);

/// Kawałek odpowiedzi ze strumienia SSE; `Ok(None)` dla wierszy bez danych.
fn fragment(linia: &str) -> Result<Option<Kawalek>, String> {
    let Some(dane) = linia.trim().strip_prefix("data:").map(str::trim) else {
        return Ok(None);
    };
    let v: Value = serde_json::from_str(dane).map_err(|_| "zepsuty strumień odpowiedzi".to_owned())?;
    if let Some(e) = v.get("error").filter(|e| !e.is_null()) {
        return Err(e.to_string().chars().take(200).collect());
    }
    let delta = &v["choices"][0]["delta"];
    let mysl = delta["reasoning_content"].as_str().or(delta["reasoning"].as_str());
    Ok(Some((
        delta["content"].as_str().unwrap_or("").to_owned(),
        mysl.map_or(0, |m| m.chars().count()),
    )))
}

impl Dostawca {
    fn zapytaj(
        &self,
        system: &str,
        tresc: &str,
        pierwszy_znak: Option<Duration>,
        koniec: Instant,
    ) -> Result<Kawalek, String> {
        let mut cialo = json!({"temperature": 0, "max_tokens": MAKS_TOKENOW});
        if let Some(m) = cialo.as_object_mut() {
            m.extend(self.dodatki.clone());
            m.insert("model".to_owned(), json!(self.model));
            m.insert("stream".to_owned(), json!(true));
            m.insert(
                "messages".to_owned(),
                json!([{"role": "system", "content": system}, {"role": "user", "content": tresc}]),
            );
        }
        let zadanie = self
            .agent
            .request_url("POST", &self.adres)
            .set("Content-Type", "application/json")
            .set("Accept", "text/event-stream")
            .set("Authorization", &format!("Bearer {}", self.klucz))
            .set("User-Agent", "jarvo-komputer");
        let (tx, rx) = channel();
        let dane = dumps(&cialo, false, false, None);
        thread::Builder::new()
            .name("jarvo-komputer-model".to_owned())
            .spawn(move || czytaj(zadanie, &dane, &tx))
            .map_err(|e| e.to_string())?;
        zbierz(&rx, pierwszy_znak, koniec)
    }
}

/// Wątek pytania: fragmenty odpowiedzi idą do kanału, koniec to jego zamknięcie. Gdy nikt już nie słucha, przestaje.
fn czytaj(zadanie: ureq::Request, dane: &str, tx: &Sender<Result<Kawalek, String>>) {
    let odp = match zadanie.send_string(dane) {
        Ok(o) => o,
        Err(ureq::Error::Status(kod, o)) => {
            let tekst: String = o.into_string().unwrap_or_default().chars().take(200).collect();
            let _ = tx.send(Err(format!("HTTP {kod}: {tekst}")));
            return;
        }
        Err(e) => {
            let _ = tx.send(Err(e.to_string()));
            return;
        }
    };
    for linia in BufReader::new(odp.into_reader()).lines() {
        if linia.as_ref().is_ok_and(|l| l.trim() == "data: [DONE]") {
            return;
        }
        let czesc = linia.map_err(|e| e.to_string()).and_then(|l| fragment(&l)).transpose();
        if czesc.is_some_and(|c| tx.send(c).is_err()) {
            return;
        }
    }
}

fn zbierz(
    rx: &Receiver<Result<Kawalek, String>>,
    pierwszy_znak: Option<Duration>,
    koniec: Instant,
) -> Result<Kawalek, String> {
    let start = Instant::now();
    let (mut tekst, mut myslenie) = (String::new(), 0);
    loop {
        let do_kiedy = match pierwszy_znak {
            Some(p) if tekst.is_empty() => koniec.min(start + p),
            _ => koniec,
        };
        match rx.recv_timeout(do_kiedy.saturating_duration_since(Instant::now())) {
            Ok(czesc) => {
                let (tresc, mysl) = czesc?;
                tekst.push_str(&tresc);
                myslenie += mysl;
            }
            Err(RecvTimeoutError::Timeout) => {
                return Err(format!("brak odpowiedzi w {:.1} s", start.elapsed().as_secs_f64()));
            }
            Err(RecvTimeoutError::Disconnected) if tekst.trim().is_empty() => return Err("pusta odpowiedź".to_owned()),
            Err(RecvTimeoutError::Disconnected) => return Ok((tekst, myslenie)),
        }
    }
}
