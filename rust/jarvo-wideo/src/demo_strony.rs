//! `demo_strony.py`: nagranie przejścia po stronie (Playwright przez `przegladarka`): rozpoznanie elementów,
//! próba scenariusza bez nagrywania, nagranie MP4 z kursorem i napisami kroków, SRT i oś kroków.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Instant;

use serde_json::{Map, Number, Value};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::json as fjson;
use jarvo_fundament::przenosne::{Kodowanie, czytaj_tekst};
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, tekst_sciezki, zaokraglij, zaokraglij_do_int};
use crate::html_wideo::{urljoin_py, urlsplit_py};
use crate::narzedzia;
use crate::przegladarka::{OpcjeStrony, Przegladarka, blad_przegladarki};
use crate::wideo_lib as wl;

static SCHEMAT: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("schematy/demo_strony.json")).expect("schemat demo_strony.json")
});

const TYPY: [&str; 8] = [
    "napis", "idz", "klik", "wpisz", "wybierz", "przewin", "najedz", "czekaj",
];
const LOKALNE: [&str; 4] = ["localhost", "127.0.0.1", "0.0.0.0", "::1"];
const PISANIE_MS: i64 = 35;

fn pauzy(typ: &str) -> f64 {
    match typ {
        "start" => 2.0,
        "idz" => 3.0,
        "klik" => 2.0,
        "wpisz" => 1.0,
        "wybierz" => 1.5,
        "przewin" => 1.5,
        "najedz" => 0.6,
        "napis" => 1.2,
        "koniec" => 3.0,
        _ => 1.0,
    }
}

const KURSOR_JS: &str = r#"() => {
  if (document.getElementById('jarvo-kursor')) return;
  const c = document.createElement('div');
  c.id = 'jarvo-kursor';
  c.innerHTML = '<svg width="26" height="26" viewBox="0 0 24 24"><path d="M5 3L19 12L12 13L9 20L5 3Z" fill="white" stroke="black" stroke-width="1.5" stroke-linejoin="round"/></svg>';
  c.style.cssText = 'position:fixed;z-index:2147483647;pointer-events:none;width:26px;height:26px;left:-40px;top:-40px;'
    + 'transition:left .08s linear,top .08s linear;filter:drop-shadow(1px 2px 2px rgba(0,0,0,.35))';
  document.documentElement.appendChild(c);
  const p = window.__jarvoKursor;
  if (p) { c.style.left = p[0] + 'px'; c.style.top = p[1] + 'px'; }
  document.addEventListener('mousemove', e => {
    c.style.left = e.clientX + 'px'; c.style.top = e.clientY + 'px'; window.__jarvoKursor = [e.clientX, e.clientY];
  }, true);
}"#;

const PASEK_JS: &str = r#"(tekst) => {
  let b = document.getElementById('jarvo-napis');
  if (!b) {
    b = document.createElement('div');
    b.id = 'jarvo-napis';
    b.style.cssText = 'position:fixed;left:0;right:0;bottom:0;z-index:2147483646;pointer-events:none;text-align:center;'
      + 'padding:14px 28px;background:rgba(10,10,12,.78);color:#fff;font:600 20px/1.35 system-ui,-apple-system,"Segoe UI",sans-serif;'
      + 'letter-spacing:.2px;transition:opacity .3s;opacity:0';
    document.documentElement.appendChild(b);
  }
  if (tekst) { b.textContent = tekst; b.style.opacity = '1'; } else { b.style.opacity = '0'; }
}"#;

const WARSTWA_JS: &str = r#"() => {
  let top = null;
  try { top = [...document.querySelectorAll('dialog[open], :popover-open')].pop() || null; }
  catch (e) { top = [...document.querySelectorAll('dialog[open]')].pop() || null; }
  const host = top || document.documentElement;
  for (const id of ['jarvo-napis', 'jarvo-kursor']) {
    const el = document.getElementById(id);
    if (el && el.parentElement !== host) host.appendChild(el);
  }
}"#;

const ELEMENTY_JS: &str = r#"() => {
  const out = [];
  document.querySelectorAll('a[href], button, input, select, textarea, [role=button], [contenteditable=true]').forEach(el => {
    const r = el.getBoundingClientRect();
    if (!r.width || !r.height || getComputedStyle(el).visibility === 'hidden') return;
    const tekst = (el.innerText || el.value || '').trim().replace(/\s+/g, ' ').slice(0, 50);
    let sel = el.id ? '#' + el.id : el.name ? `${el.tagName.toLowerCase()}[name="${el.name}"]` : '';
    if (!sel && tekst && ['A', 'BUTTON'].includes(el.tagName)) sel = `text=${tekst}`;
    out.push({tag: el.tagName.toLowerCase(), typ: el.type || '', nazwa: el.name || '', placeholder: el.placeholder || '',
              tekst, rola: el.getAttribute('role') || '', href: el.getAttribute('href') || '', selektor: sel,
              opcje: el.tagName === 'SELECT' ? Array.from(el.options).map(o => o.text.trim()).slice(0, 12) : undefined});
  });
  return out;
}"#;

fn ensure_playwright() -> Result<(), BladSkryptu> {
    narzedzia::wymagaj_playwright("", "JARVO_DEMO_REEXEC", "brak playwright w Pythonie", "")
}

fn tekst_val(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        inne => fjson::tekst_pythona(inne),
    }
}

fn liczba_f64_value(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn wczytaj(path: &Path) -> Result<Value, BladSkryptu> {
    let t = czytaj_tekst(path, Kodowanie::Utf8, 10)?;
    Ok(parsuj_json(&t)?)
}

fn typ_kroku(k: &Value) -> Option<&'static str> {
    let obj = k.as_object()?;
    TYPY.iter().copied().find(|t| obj.contains_key(*t))
}

fn host(url: &str) -> String {
    let (_, netloc, _, _, _) = urlsplit_py(url);
    let hostport = netloc.rsplit('@').next().unwrap_or("");
    let h = if let Some(reszta) = hostport.strip_prefix('[') {
        match reszta.find(']') {
            Some(i) => &reszta[..i],
            None => hostport,
        }
    } else {
        hostport.split(':').next().unwrap_or("")
    };
    h.to_lowercase()
}

fn dozwolony(url: &str, sc: &Map<String, Value>) -> bool {
    let h = host(url);
    if h.is_empty() {
        return true;
    }
    let mut dozw: Vec<String> = Vec::new();
    if let Some(Value::String(u)) = sc.get("url") {
        dozw.push(host(u));
    }
    if let Some(Value::Array(ds)) = sc.get("domeny")
        && !ds.is_empty()
    {
        for d in ds {
            let s = tekst_val(d).to_lowercase();
            dozw.push(s.trim_start_matches('.').to_owned());
        }
    }
    if LOKALNE.contains(&h.as_str()) {
        return true;
    }
    dozw.iter()
        .any(|d| !d.is_empty() && (h == *d || h.ends_with(&format!(".{d}"))))
}

fn sprawdz_scenariusz(sc: &Value) -> Result<Vec<String>, BladSkryptu> {
    let Some(obj) = sc.as_object() else {
        return Err(traceback(
            "AttributeError",
            format!("'{}' object has no attribute 'get'", fjson::typ_pythona(sc)),
        ));
    };
    let mut bledy: Vec<String> = Vec::new();
    let url_val = obj.get("url").cloned().unwrap_or(Value::Null);
    let url_s = if !fjson::prawdziwa(&url_val) {
        String::new()
    } else {
        tekst_val(&url_val)
    };
    if !(url_s.starts_with("http://") || url_s.starts_with("https://")) {
        bledy.push("url: adres http(s) strony startowej".to_owned());
    }
    let rozmiar = obj
        .get("rozmiar")
        .cloned()
        .unwrap_or_else(|| serde_json::json!([1280, 720]));
    let rozmiar_ok = match &rozmiar {
        Value::Array(a) if a.len() == 2 => a.iter().all(|x| match x {
            Value::Number(n) => n.as_i64().is_some_and(|v| (320..=3840).contains(&v)),
            _ => false,
        }),
        _ => false,
    };
    if !rozmiar_ok {
        bledy.push("rozmiar: [szerokość, wysokość] w pikselach (320–3840)".to_owned());
    }
    let tempo = fjson::float_json(obj.get("tempo").unwrap_or(&Value::from(1.0)))?;
    if !(0.25..=3.0).contains(&tempo) {
        bledy.push("tempo: 0,25–3 (mnożnik pauz)".to_owned());
    }
    let skala = fjson::float_json(obj.get("skala").unwrap_or(&Value::from(1)))?;
    if !(1.0..=3.0).contains(&skala) {
        bledy.push("skala: 1–3 (rozmiar filmu / rozmiar strony; 1,5 = pion 1080×1920 z układem telefonu)".to_owned());
    }
    let pusta: Vec<Value> = Vec::new();
    let kroki: &Vec<Value> = match obj.get("kroki") {
        Some(Value::Array(a)) if !a.is_empty() => a,
        Some(Value::Array(_)) | Some(Value::Null) | None => &pusta,
        Some(inne) if fjson::prawdziwa(inne) => {
            return Err(traceback(
                "TypeError",
                format!("'{}' object is not iterable", fjson::typ_pythona(inne)),
            ));
        }
        Some(_) => &pusta,
    };
    if kroki.is_empty() {
        bledy.push("kroki: co najmniej jeden krok".to_owned());
    }
    for (i, k) in kroki.iter().enumerate() {
        let n = i + 1;
        let t = typ_kroku(k);
        let Some(t) = t else {
            bledy.push(format!("krok {n}: nieznany typ (dozwolone: {})", TYPY.join(", ")));
            continue;
        };
        let ko = k.as_object().cloned().unwrap_or_default();
        if matches!(t, "klik" | "wpisz" | "wybierz" | "najedz") {
            let v = ko.get(t).cloned().unwrap_or(Value::Null);
            if tekst_val(&v).trim().is_empty() {
                bledy.push(format!("krok {n}: {t} wymaga selektora"));
            }
        }
        if t == "wpisz" {
            let ma_tekst = ko.contains_key("tekst");
            let ma_env = ko.contains_key("tekst_env");
            if (ma_tekst && ma_env) || (!ma_tekst && !ma_env) {
                bledy.push(format!("krok {n}: wpisz wymaga dokładnie jednego z: tekst, tekst_env"));
            } else if ma_env {
                let nazwa = tekst_val(ko.get("tekst_env").unwrap_or(&Value::Null));
                if std::env::var(&nazwa).map(|s| s.is_empty()).unwrap_or(true) {
                    bledy.push(format!("krok {n}: brak zmiennej środowiskowej {nazwa}"));
                }
            }
            if ma_tekst {
                let sel = tekst_val(ko.get(t).unwrap_or(&Value::Null)).to_lowercase();
                if ["pass", "hasl", "haslo", "password"].iter().any(|s| sel.contains(*s)) {
                    bledy.push(format!(
                        "krok {n}: hasło tylko przez tekst_env (zmienna środowiskowa), nie w scenariuszu"
                    ));
                }
            }
        }
        if t == "wybierz" && !ko.get("opcja").is_some_and(fjson::prawdziwa) {
            bledy.push(format!("krok {n}: wybierz wymaga pola opcja (tekst opcji)"));
        }
        if t == "idz" {
            let cel = tekst_val(ko.get("idz").unwrap_or(&Value::Null));
            let base = if prawdziwy_str(obj.get("url")) {
                tekst_val(obj.get("url").unwrap_or(&Value::Null))
            } else {
                String::new()
            };
            let pelny = urljoin_py(&base, &cel);
            if !dozwolony(&pelny, obj) {
                bledy.push(format!(
                    "krok {n}: {cel} jest poza stroną i listą domeny (nagrywamy tylko nasz podgląd albo stronę użytkownika)"
                ));
            }
        }
        if t == "czekaj" {
            let v = fjson::float_json(ko.get("czekaj").unwrap_or(&Value::Null))?;
            if !(v > 0.0 && v <= 30.0) {
                bledy.push(format!("krok {n}: czekaj 0–30 s"));
            }
        }
    }
    if prawdziwy_str(obj.get("url")) && !dozwolony(&url_s, obj) {
        bledy.push("url poza listą domen".to_owned());
    }
    Ok(bledy)
}

fn prawdziwy_str(v: Option<&Value>) -> bool {
    matches!(v, Some(Value::String(s)) if !s.is_empty())
}

fn pauza(k: &Map<String, Value>, typ: &str, tempo: f64) -> Result<f64, BladSkryptu> {
    let v = match k.get("pauza") {
        Some(v) => v.clone(),
        None => Value::from(pauzy(typ)),
    };
    Ok(fjson::float_json(&v)? * tempo)
}

fn etykieta(k: &Map<String, Value>) -> String {
    if let Some(e) = k.get("etykieta")
        && fjson::prawdziwa(e)
    {
        return tekst_val(e);
    }
    let t = typ_kroku(&Value::Object(k.clone())).unwrap_or("?");
    let v = k.get(t).cloned().unwrap_or(Value::Null);
    format!("{t} {}", tekst_val(&v))
}

fn srt_czas(s: f64) -> String {
    let ms = zaokraglij_do_int(0.0f64.max(s) * 1000.0);
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3600000,
        ms / 60000 % 60,
        ms / 1000 % 60,
        ms % 1000
    )
}

fn srt(napisy: &[(f64, f64, String)]) -> String {
    let mut out = String::new();
    for (i, (a, b, t)) in napisy.iter().enumerate() {
        if !t.is_empty() && b > a {
            out.push_str(&format!("{}\n{} --> {}\n{}\n\n", i + 1, srt_czas(*a), srt_czas(*b), t));
        }
    }
    out
}

fn os_z_krokow(zdarzenia: &[Value], koniec: f64) -> Vec<(f64, f64, String)> {
    let mut out: Vec<(f64, f64, String)> = Vec::new();
    let mut akt: Option<(f64, String)> = None;
    for z in zdarzenia {
        let typ = z.get("typ").and_then(Value::as_str).unwrap_or("");
        if typ != "napis" {
            continue;
        }
        let t = z.get("t").and_then(Value::as_f64).unwrap_or(0.0);
        let tekst_val_ = z.get("tekst").cloned().unwrap_or(Value::Null);
        if let Some((at, atekst)) = akt.take() {
            out.push((at, t, atekst));
        }
        if fjson::prawdziwa(&tekst_val_) {
            akt = Some((t, tekst_val(&tekst_val_)));
        }
    }
    if let Some((at, atekst)) = akt {
        out.push((at, koniec, atekst));
    }
    out
}

fn ostatnia_sciezka_resolve(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| {
        if p.is_absolute() {
            p.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|d| d.join(p))
                .unwrap_or_else(|_| p.to_path_buf())
        }
    })
}

fn with_suffix(p: &Path, sufiks: &str) -> PathBuf {
    let nazwa = edytor::nazwa_sciezki(p);
    let obecny = edytor::sufiks_sciezki(p);
    let nowa = if obecny.is_empty() {
        format!("{nazwa}{sufiks}")
    } else {
        format!("{}{}", &nazwa[..nazwa.len() - obecny.len()], sufiks)
    };
    edytor::z_nazwa(p, &nowa)
}

fn zapisz_tekst_py(p: &Path, tekst: &str) -> Result<(), BladSkryptu> {
    let dane: std::borrow::Cow<'_, str> = if cfg!(windows) {
        std::borrow::Cow::Owned(tekst.replace('\n', "\r\n"))
    } else {
        std::borrow::Cow::Borrowed(tekst)
    };
    fs::write(p, dane.as_bytes()).map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, p)))
}

struct RezultatGraj {
    zdarzenia: Vec<Value>,
    bledy: Vec<String>,
    start: f64,
    koniec: f64,
    sciezka: Option<PathBuf>,
}

struct Rezyser<'a> {
    br: &'a mut Przegladarka,
    sc: Value,
    nagranie: bool,
    pasek: bool,
    t0: Option<Instant>,
    tempo: f64,
    zdarzenia: Vec<Value>,
    bledy: Vec<String>,
    napis: Value,
}

impl Rezyser<'_> {
    fn t(&self) -> f64 {
        self.t0.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0)
    }

    fn czekaj(&mut self, s: f64) -> Result<(), BladSkryptu> {
        if self.nagranie && s > 0.0 {
            let pierwsze = (s.min(0.3) * 1000.0) as i64;
            self.br.wait_for_timeout(pierwsze)?;
            self.br.evaluate(WARSTWA_JS, Value::Null)?;
            if s > 0.3 {
                let drugie = ((s - 0.3) * 1000.0) as i64;
                self.br.wait_for_timeout(drugie)?;
            }
        }
        Ok(())
    }

    fn nakladki(&mut self) -> Result<(), BladSkryptu> {
        if self.nagranie {
            self.br.evaluate(KURSOR_JS, Value::Null)?;
            if self.pasek {
                self.br.evaluate(PASEK_JS, self.napis.clone())?;
            }
        }
        Ok(())
    }

    fn idz(&mut self, url: &str) -> Result<(), BladSkryptu> {
        let base = self.sc.get("url").map(tekst_val).unwrap_or_default();
        let cel = urljoin_py(&base, url);
        let Some(obj) = self.sc.as_object() else {
            return Err(traceback("AttributeError", "'NoneType' object has no attribute 'get'"));
        };
        if !dozwolony(&cel, obj) {
            return Err(BladSkryptu::SystemExit(format!("przejście poza stronę: {cel}")));
        }
        if let Some(blad) = self.br.goto(&cel, "load", None)? {
            return Err(blad_przegladarki(blad));
        }
        let _ = self.br.wait_load_state("networkidle", Some(8000))?;
        self.nakladki()
    }

    fn element(&mut self, sel: &str, n: usize, opis: &str) -> Result<bool, BladSkryptu> {
        if self.br.loc_wait_visible(sel, 5000)? {
            return Ok(true);
        }
        let widoczne = self.br.evaluate(ELEMENTY_JS, Value::Null)?;
        let lista: Vec<String> = widoczne
            .as_array()
            .map(|a| {
                a.iter()
                    .take(40)
                    .map(|e| {
                        let tag = e.get("tag").and_then(Value::as_str).unwrap_or("");
                        let selektor = e.get("selektor").and_then(Value::as_str).unwrap_or("");
                        let tekst = e.get("tekst").and_then(Value::as_str).unwrap_or("");
                        format!("{tag} {selektor} „{tekst}”")
                    })
                    .collect()
            })
            .unwrap_or_default();
        let url = self.br.url()?;
        self.bledy.push(format!(
            "krok {n} ({opis}): nie widać elementu {} na {url}\n  widoczne:\n    {}",
            system::repr_napisu(sel),
            lista.join("\n    ")
        ));
        Ok(false)
    }

    fn ruch(&mut self, sel: &str, idx: i64) -> Result<(), BladSkryptu> {
        if !self.nagranie {
            return Ok(());
        }
        self.br.loc_scroll_if_needed(sel, idx)?;
        self.br.wait_for_timeout(250)?;
        if let Some((x, y, w, h)) = self.br.loc_box(sel, idx)? {
            self.br.mouse_move(x + w / 2.0, y + h / 2.0, Some(14))?;
            self.br.wait_for_timeout((350.0 * self.tempo) as i64)?;
        }
        Ok(())
    }

    fn krok(&mut self, n: usize, k: &Value) -> Result<(), BladSkryptu> {
        let ko = k.as_object().cloned().unwrap_or_default();
        let typ = typ_kroku(k).unwrap_or("?");
        let opis = etykieta(&ko);
        let mut ev = Map::new();
        ev.insert("t".to_owned(), liczba_f64_value(zaokraglij(self.t(), 3)));
        ev.insert("typ".to_owned(), Value::String(typ.to_owned()));
        ev.insert("krok".to_owned(), Value::from(n as i64));
        ev.insert("opis".to_owned(), Value::String(opis.clone()));
        if typ == "napis" {
            ev.insert("tekst".to_owned(), ko.get("napis").cloned().unwrap_or(Value::Null));
        }
        self.zdarzenia.push(Value::Object(ev));
        match typ {
            "napis" => {
                self.napis = ko.get("napis").cloned().unwrap_or(Value::Null);
                if self.nagranie && self.pasek {
                    self.br.evaluate(PASEK_JS, self.napis.clone())?;
                }
            }
            "idz" => {
                let cel = tekst_val(ko.get("idz").unwrap_or(&Value::Null));
                self.idz(&cel)?;
            }
            "czekaj" => {
                let v = fjson::float_json(ko.get("czekaj").unwrap_or(&Value::Null))?;
                self.czekaj(v)?;
                return Ok(());
            }
            "przewin" => {
                let cel = ko.get("przewin").cloned().unwrap_or(Value::Null);
                if let Value::Number(num) = &cel
                    && let Some(cf) = num.as_f64()
                {
                    let rozmiar = self
                        .sc
                        .get("rozmiar")
                        .and_then(Value::as_array)
                        .cloned()
                        .unwrap_or_else(|| vec![Value::from(1280), Value::from(720)]);
                    let w = rozmiar.first().and_then(Value::as_f64).unwrap_or(1280.0);
                    let h = rozmiar.get(1).and_then(Value::as_f64).unwrap_or(720.0);
                    let sk = fjson::float_json(self.sc.get("skala").unwrap_or(&Value::from(1)))?;
                    let kursor = self.br.evaluate("() => window.__jarvoKursor", Value::Null)?;
                    if !fjson::prawdziwa(&kursor) {
                        self.br.mouse_move(w / sk / 2.0, h / sk / 2.0, None)?;
                    }
                    for _ in 0..12 {
                        self.br.mouse_wheel(cf / 12.0)?;
                        self.br.wait_for_timeout(if self.nagranie { 45 } else { 5 })?;
                    }
                } else {
                    let sel = tekst_val(&cel);
                    if self.element(&sel, n, &opis)? {
                        self.br.loc_scroll_center(&sel, 0)?;
                    }
                }
            }
            "najedz" => {
                let sel = tekst_val(ko.get("najedz").unwrap_or(&Value::Null));
                let maks = ko.get("max").and_then(Value::as_i64).unwrap_or(5);
                let ile = self.br.loc_count(&sel)?;
                for i in 0..ile.min(maks) {
                    if self.br.loc_visible(&sel, i)? {
                        self.ruch(&sel, i)?;
                        let p = pauza(&ko, typ, self.tempo)?;
                        self.czekaj(p)?;
                    }
                }
                if self.br.loc_count(&sel)? == 0 {
                    self.element(&sel, n, &opis)?;
                }
                return Ok(());
            }
            _ => {
                let sel = tekst_val(ko.get(typ).unwrap_or(&Value::Null));
                if !self.element(&sel, n, &opis)? {
                    return Ok(());
                }
                self.ruch(&sel, 0)?;
                if typ == "klik" {
                    let adres = self.br.url()?;
                    self.br.loc_click(&sel, 0)?;
                    let _ = self.br.wait_load_state("load", None)?;
                    let nowy = self.br.url()?;
                    if nowy != adres {
                        let Some(obj) = self.sc.as_object() else {
                            return Err(traceback("AttributeError", "'NoneType' object has no attribute 'get'"));
                        };
                        if !dozwolony(&nowy, obj) {
                            return Err(BladSkryptu::SystemExit(format!("klik wyprowadził poza stronę: {nowy}")));
                        }
                        self.nakladki()?;
                    }
                } else if typ == "wpisz" {
                    let tekst = if let Some(env) = ko.get("tekst_env") {
                        let nazwa = tekst_val(env);
                        match std::env::var(&nazwa) {
                            Ok(v) => v,
                            Err(_) => return Err(traceback("KeyError", system::repr_napisu(&nazwa))),
                        }
                    } else {
                        tekst_val(ko.get("tekst").unwrap_or(&Value::Null))
                    };
                    self.br.loc_click(&sel, 0)?;
                    self.br.loc_fill(&sel, 0, "")?;
                    if self.nagranie {
                        let delay = (PISANIE_MS as f64 * self.tempo) as i64;
                        self.br.loc_press(&sel, 0, &tekst, delay)?;
                    } else {
                        self.br.loc_fill(&sel, 0, &tekst)?;
                    }
                } else if typ == "wybierz" {
                    let opcja = tekst_val(ko.get("opcja").unwrap_or(&Value::Null));
                    let opcje = self.br.loc_options(&sel, 0)?;
                    if !opcje.iter().any(|o| o.trim() == opcja) {
                        self.bledy.push(format!("krok {n} ({opis}): brak opcji „{opcja}”"));
                        return Ok(());
                    }
                    self.br.loc_select(&sel, 0, &opcja)?;
                }
            }
        }
        let p = pauza(&ko, typ, self.tempo)?;
        self.czekaj(p)
    }
}

fn graj(sc: &Value, nagranie: bool, katalog: Option<&Path>, pasek: bool) -> Result<RezultatGraj, BladSkryptu> {
    let w = sc
        .get("rozmiar")
        .and_then(Value::as_array)
        .and_then(|a| a.first())
        .and_then(Value::as_i64)
        .unwrap_or(1280);
    let h = sc
        .get("rozmiar")
        .and_then(Value::as_array)
        .and_then(|a| a.get(1))
        .and_then(Value::as_i64)
        .unwrap_or(720);
    let sk = fjson::float_json(sc.get("skala").unwrap_or(&Value::from(1)))?;
    let mut br = Przegladarka::start()?;
    let vw = zaokraglij_do_int(w as f64 / sk);
    let vh = zaokraglij_do_int(h as f64 / sk);
    if nagranie {
        br.nowy_kontekst(vw, vh, 1.0, 15000, katalog.map(|k| (k, vw, vh)))?;
    } else {
        br.nowy_kontekst(vw, vh, 1.0, 15000, None)?;
    }
    let tempo = fjson::float_json(sc.get("tempo").unwrap_or(&Value::from(1.0)))?;
    let t_ctx = Instant::now();
    let mut r = Rezyser {
        br: &mut br,
        sc: sc.clone(),
        nagranie,
        pasek,
        t0: Some(t_ctx),
        tempo,
        zdarzenia: Vec::new(),
        bledy: Vec::new(),
        napis: Value::Null,
    };
    let url = r.sc.get("url").map(tekst_val).unwrap_or_default();
    let wynik = (|| -> Result<(f64, f64), BladSkryptu> {
        r.idz(&url)?;
        let start = t_ctx.elapsed().as_secs_f64();
        r.t0 = Some(Instant::now());
        let p_start = pauza(&Map::new(), "start", r.tempo)?;
        r.czekaj(p_start)?;
        let kroki = r.sc.get("kroki").and_then(Value::as_array).cloned().unwrap_or_default();
        for (i, k) in kroki.iter().enumerate() {
            r.krok(i + 1, k)?;
        }
        let p_koniec = pauza(&Map::new(), "koniec", r.tempo)?;
        r.czekaj(p_koniec)?;
        Ok((start, r.t()))
    })();
    let (start, koniec) = wynik?;
    let zdarzenia = std::mem::take(&mut r.zdarzenia);
    let bledy = std::mem::take(&mut r.bledy);
    drop(r);
    let video = br.zamknij_kontekst()?;
    br.zamknij();
    Ok(RezultatGraj {
        zdarzenia,
        bledy,
        start,
        koniec,
        sciezka: if nagranie { video.map(PathBuf::from) } else { None },
    })
}

fn do_mp4(webm: &Path, mp4: &Path, start: f64, dlugosc: f64, rozmiar: &[i64]) -> Result<(), BladSkryptu> {
    if let Some(par) = mp4.parent()
        && !par.as_os_str().is_empty()
    {
        fs::create_dir_all(par).map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, par)))?;
    }
    let w = rozmiar.first().copied().unwrap_or(1280);
    let h = rozmiar.get(1).copied().unwrap_or(720);
    let kod = wl::koder_wideo(20, "medium", false, None).map_err(BladSkryptu::from)?;
    let mut cmd: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
    ];
    cmd.extend(kod.wejscie.iter().cloned());
    cmd.extend([
        "-ss".to_owned(),
        format!("{start:.3}"),
        "-i".to_owned(),
        tekst_sciezki(webm),
        "-t".to_owned(),
        format!("{dlugosc:.3}"),
        "-vf".to_owned(),
        kod.obraz(&format!("scale={w}:{h}:flags=lanczos,setsar=1")),
        "-r".to_owned(),
        "30".to_owned(),
    ]);
    cmd.extend(kod.wyjscie.iter().cloned());
    cmd.extend([
        "-movflags".to_owned(),
        "+faststart".to_owned(),
        "-an".to_owned(),
        tekst_sciezki(mp4),
    ]);
    let status = Command::new(&cmd[0])
        .args(&cmd[1..])
        .status()
        .map_err(|e| BladSkryptu::from(jarvo_fundament::blad::Blad::systemu(e, Path::new(&cmd[0]))))?;
    if !status.success() {
        let kod_wyj = status.code().unwrap_or(-1);
        let lista: Vec<String> = cmd.iter().map(|s| system::repr_napisu(s)).collect();
        return Err(traceback(
            "subprocess.CalledProcessError",
            format!(
                "Command '[{}]' returned non-zero exit status {kod_wyj}.",
                lista.join(", ")
            ),
        ));
    }
    Ok(())
}

fn proba(sc: &Value) -> Result<Vec<String>, BladSkryptu> {
    let bledy = sprawdz_scenariusz(sc)?;
    if !bledy.is_empty() {
        return Ok(bledy);
    }
    let r = graj(sc, false, None, true)?;
    Ok(r.bledy)
}

fn tekst_pola(pola: &Map<String, Value>, klucz: &str) -> Option<String> {
    pola.get(klucz).and_then(Value::as_str).map(str::to_owned)
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    match cmd.as_str() {
        "rozpoznaj" => cmd_rozpoznaj(&pola),
        "proba" => cmd_proba(&pola),
        "nagraj" => cmd_nagraj(&pola),
        inne => Err(traceback("KeyError", system::repr_napisu(inne))),
    }
}

fn cmd_rozpoznaj(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    ensure_playwright()?;
    let urls: Vec<String> = pola
        .get("url")
        .and_then(Value::as_array)
        .map(|a| a.iter().map(tekst_val).collect())
        .unwrap_or_default();
    let mut br = Przegladarka::start()?;
    br.nowa_strona(&OpcjeStrony {
        szer: 1280,
        wys: 720,
        skala: 1.0,
        timeout_ms: 30000,
    })?;
    let mut wynik = Map::new();
    for url in &urls {
        if let Some(blad) = br.goto(url, "load", None)? {
            return Err(blad_przegladarki(blad));
        }
        let tytul = br.tytul()?;
        let elementy = br.evaluate(ELEMENTY_JS, Value::Null)?;
        let liczba = elementy.as_array().map(|a| a.len()).unwrap_or(0);
        let mut wpis = Map::new();
        wpis.insert("tytul".to_owned(), Value::String(tytul));
        wpis.insert("elementy".to_owned(), elementy.clone());
        wynik.insert(url.clone(), Value::Object(wpis));
        println!("== {url} ({liczba} elementów)");
        if let Some(arr) = elementy.as_array() {
            for e in arr.iter().take(60) {
                let tag = e.get("tag").and_then(Value::as_str).unwrap_or("");
                let typ = e.get("typ").and_then(Value::as_str).unwrap_or("");
                let selektor = e.get("selektor").and_then(Value::as_str).unwrap_or("");
                let tekst = e.get("tekst").and_then(Value::as_str).unwrap_or("");
                let placeholder = e.get("placeholder").and_then(Value::as_str).unwrap_or("");
                let typ_br = if typ.is_empty() {
                    String::new()
                } else {
                    format!("[{typ}]")
                };
                let sel_txt = if selektor.is_empty() {
                    "(bez selektora)"
                } else {
                    selektor
                };
                let opis = if !tekst.is_empty() { tekst } else { placeholder };
                let opcje = match e.get("opcje").and_then(Value::as_array) {
                    Some(o) if !o.is_empty() => {
                        let lista: Vec<String> = o.iter().map(tekst_val).collect();
                        format!(" opcje: {}", lista.join(", "))
                    }
                    _ => String::new(),
                };
                println!("  {tag}{typ_br} {sel_txt} „{opis}”{opcje}");
            }
        }
    }
    br.zamknij();
    if let Some(o) = tekst_pola(pola, "o") {
        let tekst = fjson::dumps(&Value::Object(wynik), false, false, Some(1));
        zapisz_tekst_py(Path::new(&o), &tekst)?;
        println!("✓ {o}");
    }
    Ok(0)
}

fn cmd_proba(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let demo = tekst_pola(pola, "demo").ok_or_else(|| traceback("KeyError", "'demo'"))?;
    let sc = wczytaj(Path::new(&demo))?;
    ensure_playwright()?;
    let bledy = proba(&sc)?;
    for b in &bledy {
        println!("✗ {b}");
    }
    if bledy.is_empty() {
        let kroki = sc.get("kroki").and_then(Value::as_array).map(|a| a.len()).unwrap_or(0);
        println!("✓ próba: {kroki} kroków, wszystkie elementy widoczne");
        Ok(0)
    } else {
        println!("PRÓBA NIEUDANA: popraw selektory (demo_strony.py rozpoznaj <url>)");
        Ok(1)
    }
}

fn cmd_nagraj(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let demo = tekst_pola(pola, "demo").ok_or_else(|| traceback("KeyError", "'demo'"))?;
    let sc = wczytaj(Path::new(&demo))?;
    ensure_playwright()?;
    let bledy = proba(&sc)?;
    if !bledy.is_empty() {
        for b in &bledy {
            println!("✗ {b}");
        }
        return Err(BladSkryptu::SystemExit("próba nieudana: nic nie nagrano".to_owned()));
    }
    if system::ktory(std::ffi::OsStr::new("ffmpeg"), None).is_none() {
        return Err(BladSkryptu::SystemExit("brak ffmpeg".to_owned()));
    }
    let o = tekst_pola(pola, "o").ok_or_else(|| traceback("KeyError", "'o'"))?;
    let bez_paska = pola.get("bez_paska").and_then(Value::as_bool).unwrap_or(false);
    let out = PathBuf::from(&o);
    let tmp = wl::katalog_roboczy("demo-").map_err(BladSkryptu::from)?;
    let wynik = (|| -> Result<(RezultatGraj, Vec<i64>), BladSkryptu> {
        let r = graj(&sc, true, Some(&tmp), !bez_paska)?;
        if !r.bledy.is_empty() || r.sciezka.is_none() {
            let powody = if !r.bledy.is_empty() {
                r.bledy.join("; ")
            } else {
                "brak pliku wideo".to_owned()
            };
            return Err(BladSkryptu::SystemExit(format!("nagranie przerwane: {powody}")));
        }
        let rozmiar: Vec<i64> = sc
            .get("rozmiar")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_i64).collect())
            .filter(|v: &Vec<i64>| v.len() == 2)
            .unwrap_or_else(|| vec![1280, 720]);
        let Some(sciezka) = r.sciezka.as_ref() else {
            return Err(BladSkryptu::SystemExit(
                "nagranie przerwane: brak pliku wideo".to_owned(),
            ));
        };
        do_mp4(sciezka, &out, r.start, r.koniec, &rozmiar)?;
        Ok((r, rozmiar))
    })();
    let _ = fs::remove_dir_all(&tmp);
    let (r, rozmiar) = wynik?;
    let napisy = os_z_krokow(&r.zdarzenia, r.koniec);
    zapisz_tekst_py(&with_suffix(&out, ".srt"), &srt(&napisy))?;
    let kroki = sc.get("kroki").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut kroki_obj = Map::new();
    kroki_obj.insert("url".to_owned(), sc.get("url").cloned().unwrap_or(Value::Null));
    kroki_obj.insert(
        "rozmiar".to_owned(),
        Value::Array(rozmiar.iter().map(|&v| Value::from(v)).collect()),
    );
    kroki_obj.insert("dlugosc".to_owned(), liczba_f64_value(zaokraglij(r.koniec, 2)));
    kroki_obj.insert("pasek_w_obrazie".to_owned(), Value::Bool(!bez_paska));
    kroki_obj.insert("zdarzenia".to_owned(), Value::Array(r.zdarzenia.clone()));
    zapisz_tekst_py(
        &with_suffix(&out, ".kroki.json"),
        &fjson::dumps(&Value::Object(kroki_obj), false, false, Some(1)),
    )?;
    println!(
        "✓ {} ({:.1} s, {} kroków, napisów {})",
        tekst_sciezki(&out),
        r.koniec,
        kroki.len(),
        napisy.len()
    );
    println!("MEDIA:{}", tekst_sciezki(&ostatnia_sciezka_resolve(&out)));
    Ok(0)
}

pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
