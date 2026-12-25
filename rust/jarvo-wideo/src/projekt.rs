//! `jarvo skrypt projekt`: projekt montażu z edytora HQ (Wideograf pracuje na tym samym projekcie co użytkownik).
//!
//! Port 1:1 `jarvo skrypt projekt` bez Pythona i PyO3. Projekt to `<film>.edycja.json`
//! obok filmu; zmiany idą przez `edytor` (oś, walidacja, eksport), `eksport_nle` (przekazanie do NLE),
//! `wideo_lib` (lektor, render, miejsca), `kolor_math` (auto koloru) i przeglądarkę Node + Playwright
//! (napisy i typografia rysowane tymi samymi plikami JS co edytor HQ).

use crate::klipy::RE_EBUR_I;
use crate::typografia::arg_i64;
use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Output, Stdio};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::blad::Rodzaj;
use jarvo_fundament::json::prawdziwa;
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::zlacz;
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;

use crate::bledy::{BladSkryptu, traceback, wypisz_blad};
use crate::edytor::{self, Dane, OpcjeBuild, ZasadyNapisy};
use crate::eksport_nle;
use crate::kolor_math;
use crate::narzedzia;
use crate::util;
use crate::wideo_lib;

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/projekt.json")).expect("schemat projekt.json"));

pub(crate) const FPS: [i64; 5] = [24, 25, 30, 50, 60];
pub(crate) const KARAOKE_HL: &str = "#FFE14D";
const MIN_CZESC: f64 = 0.1;
const Z_KODU_LUFS: f64 = -14.0;
const ZDANIE_ROZBIEG: f64 = 1.17;
const ZDANIE_ODSTEP: f64 = 0.83;
const ZDANIE_MAX: i64 = 2;
const SERIA_GLOSNOSC: (f64, f64) = (0.40, 0.25);
const SERIA_ODSTEP: f64 = 0.1;
const SLUCH_SR: i64 = 16000;
const SLUCH_OBECNY: f64 = -45.0;
const SLUCH_MASKA: f64 = -6.0;
const SLUCH_CZYSTO: f64 = 6.0;
const SLUCH_PRZERWA: f64 = 0.3;
const SLUCH_ZAGLUSZONE_MAX: f64 = 0.5;
const SLUCH_CZYSTE_NA: f64 = 30.0;
const SLUCH_PRZESUN: [&str; 5] = ["ruch", "przejscie", "pojawienie", "klik", "pisanie"];
const EFEKT_DL: (f64, f64) = (0.1, 4.0);
const EARSHOT_BRAK: &str = "earshot niedostępny: zainstaluj go raz poleceniem \
`jarvo skrypt narzedzia instaluj earshot` (ok. 480 MB, bez modeli).";

const EFEKTY_KODEM: [(&str, &str, Option<f64>, bool); 12] = [
    ("whoosh", "whoosh_fast/crisp", Some(0.6), true),
    ("whoosh-duzy", "pro_whoosh_big/long", Some(1.0), true),
    ("swish", "swish/flick", Some(0.35), true),
    ("klik", "pro_click/mouse", None, false),
    ("pop", "pro_pop/bloop", None, false),
    ("uderzenie", "cut_hit/punch", None, false),
    ("narastanie", "pro_riser/roll", Some(1.3), false),
    ("spadek", "sub_drop/punch", Some(1.0), false),
    ("glitch", "glitch/hit", None, false),
    ("pisanie", "typing_key/crisp", None, false),
    ("migawka", "shutter/quick", None, false),
    ("dzwonek", "notify/mid_tine", None, false),
];

const EARSHOT_ZADANIE: &str = r#"
import json, sys
from earshot.forge.sfx import sfx_render
a = json.loads(sys.argv[1])
m = sfx_render(a["id"], a["plik"], seed=a["ziarno"], **a["opcje"])["meta"]
print(json.dumps({"szczyt": float(m.get("peak_s") or 0), "dl": float(m.get("dur_s") or 0)}))
"#;

const CUE_ROLA: [(&str, &str); 19] = [
    ("whoosh", "ruch"),
    ("whip", "ruch"),
    ("riser", "narastanie"),
    ("thump", "uderzenie"),
    ("crack", "uderzenie"),
    ("sparkle", "blysk"),
    ("chime", "blysk"),
    ("pop", "pojawienie"),
    ("drip", "pojawienie"),
    ("boing", "pojawienie"),
    ("chirp", "pojawienie"),
    ("click", "klik"),
    ("tick", "klik"),
    ("step", "klik"),
    ("scratch", "przejscie"),
    ("splash", "przejscie"),
    ("fall", "ruch"),
    ("buzz", "klik"),
    ("burner", "ruch"),
];

const NAZWY_SCIEZEK: [(&str, &str); 3] = [("glos", "Głos"), ("efekty", "Efekty"), ("muzyka", "Muzyka")];

const RODZINY_JS: &str = r#"(plany) => {
    const out = new Set(), rodzina = (f) => (f.match(/px (.*)$/) || [0, f])[1].split(",")[0].trim().replace(/^['"]|['"]$/g, "");
    for (const P of plany) {
        for (const t of P.texts || []) out.add(rodzina(textFont(t, 1920, 1080).font));
        if (P.typo && typeof typoFonty === "function") for (const [f] of typoFonty(P, 1080, 1920)) out.add(rodzina(f));
    }
    return [...out];
}"#;

const TEXT_PNG_JS: &str = r#"async ([t, W, H, hi]) => {
    await fontLoad(textFont(t, H, W).font, t.text);
    const c = document.createElement("canvas"); c.width = W; c.height = H;
    drawText(c.getContext("2d"), t, W, H, hi);
    return c.toDataURL("image/png");
}"#;

const TYPO_KLATKI_JS: &str = r#"async ([P, W, H, fps, total, warstwa, partia]) => {
    for (const [f, txt] of typoFonty(P, W, H)) await fontLoad(f, txt);
    const segs = typoOdcinki(P, fps, total, warstwa);
    const c = document.createElement("canvas"); c.width = W; c.height = H;
    const g = c.getContext("2d");
    const out = [];
    for (const s of segs) {
        if (!s.podpis) { out.push([s.od, s.do, null]); continue; }
        g.clearRect(0, 0, W, H);
        typoRysuj(g, P, W, H, (s.od + 0.5) / fps, warstwa);
        out.push([s.od, s.do, partia ? c.toDataURL("image/png") : ""]);
    }
    return out;
}"#;

const ARKUSZ_JS: &str = r##"async ([P, W, H, kadry, cols]) => {
    const plany = kadry.map((k) => (k[3] ? { typo: k[3] } : P));          // kafel może mieć własny plan (arkusz stylów)
    for (const Q of new Set(plany)) for (const [f, txt] of typoFonty(Q, W, H)) await fontLoad(f, txt);
    const cw = Math.min(W, 420), ch = Math.round(cw * H / W), rows = Math.ceil(kadry.length / cols);
    const sheet = document.createElement("canvas"); sheet.width = cw * cols; sheet.height = ch * rows;
    const sg = sheet.getContext("2d"); sg.fillStyle = "#111"; sg.fillRect(0, 0, sheet.width, sheet.height);
    const c = document.createElement("canvas"); c.width = W; c.height = H; const g = c.getContext("2d");
    const oc = document.createElement("canvas"); oc.width = W; oc.height = H; const o = oc.getContext("2d");
    for (let i = 0; i < kadry.length; i++) {
        const [src, t, maska, , podpis] = kadry[i], Q = plany[i];
        const img = new Image(); img.src = src; await img.decode();
        g.clearRect(0, 0, W, H); typoKameraObraz(g, img, Q, W, H, t);     // film przez wirtualną kamerę planu
        typoRysuj(g, Q, W, H, t, "tyl");
        if (maska) {          // osoba nad warstwą „za osobą”: klatka przycięta sylwetką (oba przez tę samą kamerę)
            const m = new Image(); m.src = maska; await m.decode();
            o.globalCompositeOperation = "source-over"; o.clearRect(0, 0, W, H); typoKameraObraz(o, img, Q, W, H, t);
            o.globalCompositeOperation = "destination-in"; typoKameraObraz(o, m, Q, W, H, t);
            g.drawImage(oc, 0, 0);
        }
        typoRysuj(g, Q, W, H, t, "przod");
        const x = (i % cols) * cw, y = Math.floor(i / cols) * ch, napis = podpis || t.toFixed(2) + " s";
        sg.drawImage(c, x, y, cw, ch);
        sg.font = "600 14px system-ui, sans-serif";
        sg.fillStyle = "rgba(0,0,0,.7)"; sg.fillRect(x, y, sg.measureText(napis).width + 12, 22); sg.fillStyle = "#FFE14D";
        sg.fillText(napis, x + 6, y + 16);
    }
    return sheet.toDataURL("image/jpeg", 0.86);
}"##;

const NODE_DRIVER_JS: &str = r##"
const readline = require('readline');
let chromium;
try { ({ chromium } = require(require('fs').existsSync(process.env.NODE_PATH + '/playwright') ? 'playwright' : 'playwright-core')); } catch (e) { console.error(String(e && e.stack ? e.stack : e)); process.exit(1); }
(async () => {
  let browser = null, page = null, cbId = 0;
  const pending = new Map();
  const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
  const send = (o) => { process.stdout.write(JSON.stringify(o) + '\n'); };
  const runEval = async (js, arg) => page.evaluate(({ js, arg }) => {
    const fn = (0, eval)('(' + js + ')');
    return typeof fn === 'function' ? fn(arg) : fn;
  }, { js, arg });
  const handle = async (cmd) => {
    try {
      if (cmd.op === 'init') {
        const opts = {};
        if (cmd.exe) opts.executablePath = cmd.exe;
        if (cmd.env) opts.env = cmd.env;
        browser = await chromium.launch(opts);
        page = await browser.newPage();
        await page.setContent('<!doctype html><meta charset=utf-8><body></body>');
        await page.addScriptTag({ content: cmd.napisy_js });
        if (cmd.typo_js !== null && cmd.typo_js !== undefined) await page.addScriptTag({ content: cmd.typo_js });
        let rodziny = null;
        if (cmd.plany !== null && cmd.plany !== undefined) {
          const r = await runEval(cmd.rodziny_js, cmd.plany);
          rodziny = Array.from(new Set(r));
        }
        send({ ok: true, rodziny });
      } else if (cmd.op === 'style') {
        if (cmd.css) await page.addStyleTag({ content: cmd.css });
        send({ ok: true });
      } else if (cmd.op === 'expose') {
        const name = cmd.name;
        await page.exposeFunction(name, async (...args) => {
          const id = ++cbId;
          const p = new Promise((resolve, reject) => pending.set(id, { resolve, reject }));
          send({ op: 'callback', id, name, args });
          return await p;
        });
        send({ ok: true });
      } else if (cmd.op === 'callback_result') {
        const p = pending.get(cmd.id);
        if (p) {
          pending.delete(cmd.id);
          if (cmd.ok) p.resolve(cmd.result === undefined ? null : cmd.result);
          else p.reject(new Error(cmd.error || 'błąd funkcji strony'));
        }
      } else if (cmd.op === 'eval') {
        const r = await runEval(cmd.js, cmd.arg);
        send({ ok: true, result: r === undefined ? null : r });
      } else if (cmd.op === 'close') {
        if (browser) await browser.close();
        browser = null; page = null;
        send({ ok: true });
        rl.close();
        process.exit(0);
      } else {
        send({ ok: false, error: 'nieznana operacja: ' + String(cmd.op) });
      }
    } catch (e) {
      send({ ok: false, error: String(e && e.stack ? e.stack : e) });
    }
  };
  rl.on('line', (line) => {
    if (!line.trim()) return;
    let cmd;
    try { cmd = JSON.parse(line); } catch (e) { send({ ok: false, error: String(e) }); return; }
    handle(cmd);
  });
  rl.on('close', async () => { if (browser) await browser.close(); });
})();
"##;

static RE_ED_FONTS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\[\s*"([^"]+)", "([^"]+)", "(\w+)", \d+, \d+\]"#).expect("regex ED_FONTS"));
static RE_ZRODLO_SKARBCA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*\(źródło: .*\)\s*$").expect("regex źródła skarbca"));
static RE_EBUR_PK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Peak:\s+(-?[\d.]+|-inf) dBFS").expect("regex peak"));
static RE_NIE_ALNUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9-]+").expect("regex nazwy ścieżki"));

pub(crate) static PRZED_ZAPISEM: LazyLock<Mutex<HashMap<PathBuf, Option<Dane>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

// ------------------------------------------------------------------ pomocnicze

fn sciezka(s: &str) -> PathBuf {
    system::pathlib(OsStr::new(s))
}

fn zlacz_str(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

pub(crate) fn resolve(raw: &str) -> Option<PathBuf> {
    let p = sciezka(raw);
    if p.is_file() {
        Some(edytor::resolve_sciezki(&p))
    } else {
        None
    }
}

pub(crate) fn new_id(prefix: &str) -> String {
    format!("{prefix}{}", edytor::losowy_hex(10))
}

pub(crate) fn even(n: f64) -> i64 {
    edytor::_even(n)
}

fn py_g(x: f64) -> String {
    edytor::py_g(x)
}

fn plus_g(x: f64) -> String {
    let s = edytor::py_g(x);
    if s.starts_with('-') || s.starts_with('+') {
        s
    } else {
        format!("+{s}")
    }
}

fn plus_int(n: i64) -> String {
    if n >= 0 { format!("+{n}") } else { format!("{n}") }
}

fn ogon_znakow(s: &str, n: usize) -> String {
    let znaki: Vec<char> = s.chars().collect();
    if znaki.len() <= n {
        s.to_owned()
    } else {
        znaki[znaki.len() - n..].iter().collect()
    }
}

fn ostatnia_linia_lub(s: &str, dom: &str) -> String {
    let t = system::py_strip(s);
    if t.is_empty() {
        dom.to_owned()
    } else {
        t.lines().last().unwrap_or(dom).to_owned()
    }
}

fn typ_dane(v: &Dane) -> &'static str {
    match v {
        Dane::Null => "NoneType",
        Dane::Bool(_) => "bool",
        Dane::Int(_) => "int",
        Dane::Float(_) => "float",
        Dane::Str(_) => "str",
        Dane::Path(_) => "PosixPath",
        Dane::List(_) => "list",
        Dane::Tuple(_) => "tuple",
        Dane::Dict(_) => "dict",
    }
}

fn json_dane(tekst: &str) -> Result<Dane, BladSkryptu> {
    let v = parsuj_json(tekst)?;
    Ok(edytor::dane_z_json(&v))
}

fn czytaj_lossy(p: &Path) -> Result<String, BladSkryptu> {
    let dane = przenosne::czytaj(p, 10)?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

fn scal(d: &mut Dane, inne: &Dane) {
    if let Some(m) = inne.jako_dict() {
        for (k, v) in m {
            d.set(k, v.clone());
        }
    }
}

fn slownik_z(v: Option<&Dane>) -> Dane {
    match v {
        Some(Dane::Dict(m)) => Dane::Dict(m.clone()),
        _ => Dane::pusty(),
    }
}

fn lista_z(d: &Dane, klucz: &str) -> Vec<Dane> {
    edytor::lista_albo_pusta(d.get(klucz))
}

fn lista_mut<'a>(d: &'a mut Dane, klucz: &str) -> Result<&'a mut Vec<Dane>, BladSkryptu> {
    if !d.ma_klucz(klucz) {
        d.set(klucz, Dane::List(Vec::new()));
    }
    match d.get_mut(klucz) {
        Some(Dane::List(v)) | Some(Dane::Tuple(v)) => Ok(v),
        _ => Err(traceback(
            "AttributeError",
            format!("'{klucz}' object has no attribute 'append'"),
        )),
    }
}

fn klucz_dict_mut<'a>(d: &'a mut Dane, klucz: &str) -> Result<&'a mut Dane, BladSkryptu> {
    if !d.ma_klucz(klucz) {
        d.set(klucz, Dane::pusty());
    }
    match d.get_mut(klucz) {
        Some(x) if x.jako_dict().is_some() => Ok(x),
        _ => Err(traceback(
            "AttributeError",
            format!("'{klucz}' object has no attribute 'setdefault'"),
        )),
    }
}

fn arg_tekst(pola: &Map<String, Value>, klucz: &str) -> Option<String> {
    pola.get(klucz).and_then(Value::as_str).map(str::to_owned)
}

fn arg_tekst_wymagany(pola: &Map<String, Value>, klucz: &str) -> Result<String, BladSkryptu> {
    arg_tekst(pola, klucz).ok_or_else(|| traceback("KeyError", format!("'{klucz}'")))
}

fn arg_f64(pola: &Map<String, Value>, klucz: &str) -> Option<f64> {
    pola.get(klucz).and_then(Value::as_f64)
}

fn arg_f64_lub(pola: &Map<String, Value>, klucz: &str, dom: f64) -> f64 {
    arg_f64(pola, klucz).unwrap_or(dom)
}

fn arg_flaga(pola: &Map<String, Value>, klucz: &str) -> bool {
    pola.get(klucz).is_some_and(prawdziwa)
}

fn wartosc_f64(v: &Value) -> Result<f64, BladSkryptu> {
    match v {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| traceback("ValueError", "could not convert string to float")),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::String(s) => s.trim().parse::<f64>().map_err(|_| {
            traceback(
                "ValueError",
                format!("could not convert string to float: {}", system::repr_napisu(s)),
            )
        }),
        _ => Err(traceback(
            "TypeError",
            "float() argument must be a string or a real number",
        )),
    }
}

fn value_tekst(v: &Value) -> String {
    match v {
        Value::Null => "None".to_owned(),
        Value::Bool(b) => {
            if *b {
                "True".to_owned()
            } else {
                "False".to_owned()
            }
        }
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        inne => serde_json::to_string(inne).unwrap_or_default(),
    }
}

fn opcje_rowne(a: Option<&Dane>, b: Option<&Dane>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(x), Some(y)) => x.rownosc(y),
        _ => false,
    }
}

fn karaoke_z_arg(pola: &Map<String, Value>, argv: &[String]) -> Option<String> {
    match pola.get("karaoke") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Null) | None => {
            if bare_karaoke_w_argv(argv) {
                Some(String::new())
            } else {
                None
            }
        }
        Some(_) => None,
    }
}

fn bare_karaoke_w_argv(argv: &[String]) -> bool {
    for token in argv {
        if token == "--" {
            break;
        }
        if matches!(
            token.as_str(),
            "--ka" | "--kar" | "--kara" | "--karao" | "--karaok" | "--karaoke"
        ) {
            return true;
        }
    }
    false
}

fn shlex_split(s: &str) -> Result<Vec<String>, BladSkryptu> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut ma_token = false;
    let mut quote: Option<char> = None;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match quote {
            Some('\'') => {
                if c == '\'' {
                    quote = None;
                } else {
                    cur.push(c);
                }
            }
            Some('"') => {
                if c == '"' {
                    quote = None;
                } else if c == '\\' {
                    match chars.clone().next() {
                        Some(n @ ('"' | '\\' | '$' | '`')) => {
                            chars.next();
                            cur.push(n);
                        }
                        Some('\n') => {
                            chars.next();
                        }
                        _ => cur.push('\\'),
                    }
                } else {
                    cur.push(c);
                }
            }
            Some(_) => {}
            None => {
                if matches!(c, ' ' | '\t' | '\r' | '\n') {
                    if ma_token {
                        out.push(std::mem::take(&mut cur));
                        ma_token = false;
                    }
                } else if c == '\'' || c == '"' {
                    quote = Some(c);
                    ma_token = true;
                } else if c == '\\' {
                    match chars.next() {
                        Some(n) if n != '\n' => {
                            cur.push(n);
                            ma_token = true;
                        }
                        Some(_) => {}
                        None => return Err(traceback("ValueError", "No escaped character")),
                    }
                } else {
                    cur.push(c);
                    ma_token = true;
                }
            }
        }
    }
    if quote.is_some() {
        return Err(traceback("ValueError", "No closing quotation"));
    }
    if ma_token {
        out.push(cur);
    }
    Ok(out)
}

fn as_uri(p: &Path) -> String {
    let abs = edytor::resolve_sciezki(p);
    let mut s = edytor::as_posix(&abs);
    if !s.starts_with('/') {
        s.insert(0, '/');
    }
    let mut out = String::from("file://");
    for b in s.as_bytes() {
        let c = *b as char;
        if c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '.' | '-' | '~') {
            out.push(c);
        } else {
            out.push_str(&format!("%{:02X}", b));
        }
    }
    out
}

fn here() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = zlacz(&PathBuf::from(repo), "profiles/jarvo-wideo/scripts");
        if p.is_dir() {
            return edytor::resolve_sciezki(&p);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            let p = zlacz(korzen, "profiles/jarvo-wideo/scripts");
            if p.is_dir() {
                return edytor::resolve_sciezki(&p);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            let p = zlacz(korzen, "profiles/jarvo-wideo/scripts");
            if p.is_dir() {
                return edytor::resolve_sciezki(&p);
            }
        }
    }
    edytor::resolve_sciezki(Path::new("profiles/jarvo-wideo/scripts"))
}

fn repo_root(h: &Path) -> PathBuf {
    h.ancestors()
        .nth(3)
        .map(Path::to_path_buf)
        .unwrap_or_else(|| h.to_path_buf())
}

fn napisy_js() -> Option<PathBuf> {
    let h = here();
    let r = repo_root(&h);
    [zlacz_str(&h, "edytor_napisy.js"), zlacz(&r, "hq/web/src/44-napisy.js")]
        .into_iter()
        .find(|p| p.exists())
}

fn typo_js() -> Option<PathBuf> {
    let h = here();
    let r = repo_root(&h);
    [
        zlacz_str(&h, "edytor_typografia.js"),
        zlacz(&r, "hq/web/src/48-typografia.js"),
    ]
    .into_iter()
    .find(|p| p.exists())
}

fn kroje_dir() -> Option<PathBuf> {
    let h = here();
    let r = repo_root(&h);
    [zlacz_str(&h, "kroje"), zlacz(&r, "hq/web/fonts/kroje")]
        .into_iter()
        .find(|p| zlacz(p, "kroje.css").exists())
}

fn dzwieki_dir() -> Option<PathBuf> {
    let h = here();
    let r = repo_root(&h);
    [zlacz_str(&h, "dzwieki"), zlacz(&r, "hq/web/dzwieki")]
        .into_iter()
        .find(|p| zlacz(p, "katalog.json").exists())
}

fn ffmpeg_bin() -> String {
    match edytor::tools().get("ffmpeg") {
        Some(Dane::Str(s)) if !s.is_empty() => s.clone(),
        _ => "ffmpeg".to_owned(),
    }
}

fn uruchom_capture(cmd: &[String]) -> Result<Output, BladSkryptu> {
    let Some(program) = cmd.first() else {
        return Err(traceback("IndexError", "list index out of range"));
    };
    Command::new(program.as_str())
        .args(&cmd[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(program.as_str()))))
}

fn blad_wywolania(cmd: &[String], kod: i32) -> BladSkryptu {
    let lista_arg = cmd
        .iter()
        .map(|s| system::repr_napisu(s))
        .collect::<Vec<_>>()
        .join(", ");
    if kod < 0 {
        let numer = -kod;
        let nazwa = match numer {
            1 => Some("SIGHUP"),
            2 => Some("SIGINT"),
            3 => Some("SIGQUIT"),
            6 => Some("SIGABRT"),
            9 => Some("SIGKILL"),
            11 => Some("SIGSEGV"),
            13 => Some("SIGPIPE"),
            14 => Some("SIGALRM"),
            15 => Some("SIGTERM"),
            _ => None,
        };
        let tekst = match nazwa {
            Some(nazwa) => format!("Command '[{lista_arg}]' died with <Signals.{nazwa}: {numer}>."),
            None => format!("Command '[{lista_arg}]' died with {numer}."),
        };
        traceback("subprocess.CalledProcessError", tekst)
    } else {
        traceback(
            "subprocess.CalledProcessError",
            format!("Command '[{lista_arg}]' returned non-zero exit status {kod}."),
        )
    }
}

fn predkosc_elementu(x: &Dane) -> Result<f64, BladSkryptu> {
    match x.get("speed") {
        Some(v) if v.prawda() => Ok(edytor::float_z_dane(v)?),
        _ => Ok(1.0),
    }
}

fn uruchom_z_limitem(mut cmd: Command, program: &str, limit: Duration) -> Result<Output, BladSkryptu> {
    cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut dziecko = cmd
        .spawn()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(program))))?;
    let mut out_pipe = dziecko.stdout.take();
    let mut err_pipe = dziecko.stderr.take();
    let t_out = std::thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(p) = out_pipe.as_mut() {
            let _ = p.read_to_end(&mut v);
        }
        v
    });
    let t_err = std::thread::spawn(move || {
        let mut v = Vec::new();
        if let Some(p) = err_pipe.as_mut() {
            let _ = p.read_to_end(&mut v);
        }
        v
    });
    let start = Instant::now();
    let status = loop {
        match dziecko.try_wait() {
            Ok(Some(s)) => break Ok(s),
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(20)),
            Ok(None) => {
                let _ = dziecko.kill();
                let _ = dziecko.wait();
                break Err(traceback(
                    "subprocess.TimeoutExpired",
                    format!("Command '{program}' timed out after {} seconds", limit.as_secs()),
                ));
            }
            Err(e) => {
                let _ = dziecko.kill();
                let _ = dziecko.wait();
                break Err(BladSkryptu::from(Blad::systemu(e, Path::new(program))));
            }
        }
    };
    let stdout = t_out.join().unwrap_or_default();
    let stderr = t_err.join().unwrap_or_default();
    let status = status?;
    Ok(Output { status, stdout, stderr })
}

// ------------------------------------------------------------------ projekt: odczyt, zapis, oś czasu

pub(crate) fn tekst_default() -> Dane {
    let mut d = Dane::pusty();
    d.set("x", Dane::Float(0.5));
    d.set("y", Dane::Float(0.78));
    d.set("size", Dane::Int(72));
    d.set("color", Dane::Str("#FFFFFF".to_owned()));
    d.set("bg", Dane::Str("#000000".to_owned()));
    d.set("style", Dane::Str("shadow".to_owned()));
    d.set(
        "font",
        Dane::Str("system-ui, 'Segoe UI', Roboto, sans-serif".to_owned()),
    );
    d.set("bold", Dane::Bool(true));
    d.set("align", Dane::Str("center".to_owned()));
    d.set("maxw", Dane::Float(0.86));
    d
}

pub(crate) fn cap_default() -> Dane {
    let mut d = tekst_default();
    d.set("y", Dane::Float(0.84));
    d.set("size", Dane::Int(58));
    d.set("style", Dane::Str("outline".to_owned()));
    d.set("maxw", Dane::Float(0.84));
    d.set(
        "font",
        Dane::Str("'Bricolage Grotesque', system-ui, sans-serif".to_owned()),
    );
    d
}

pub(crate) fn pion(proj: &Dane) -> Dane {
    let cv = proj.get("canvas");
    let h = cv
        .and_then(|c| c.get("h"))
        .filter(|x| x.prawda())
        .map(|x| edytor::float_or(Some(x), 0.0))
        .unwrap_or(0.0);
    let w = cv
        .and_then(|c| c.get("w"))
        .filter(|x| x.prawda())
        .map(|x| edytor::float_or(Some(x), 0.0))
        .unwrap_or(0.0);
    if h > w {
        let mut d = Dane::pusty();
        d.set("y", Dane::Float(0.68));
        d.set("maxw", Dane::Float(0.74));
        d
    } else {
        Dane::pusty()
    }
}

fn projekt_z_pliku(film: &Path) -> Option<Dane> {
    let p = edytor::project_path(film);
    let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10).ok()?;
    let proj = parsuj_json(&tekst).ok()?;
    if proj.is_object() {
        Some(edytor::dane_z_json(&proj))
    } else {
        None
    }
}

pub(crate) fn load(film: &Path) -> Result<Dane, BladSkryptu> {
    let pp = edytor::project_path(film);
    if pp.is_file() {
        let tekst = przenosne::czytaj_tekst(&pp, Kodowanie::Utf8, 10)?;
        let proj = json_dane(&tekst)?;
        if proj.jako_dict().is_none() {
            return Err(traceback(
                "AttributeError",
                format!("'{}' object has no attribute 'get'", typ_dane(&proj)),
            ));
        }
        if proj.get("clips").is_some_and(Dane::prawda) {
            return Ok(proj);
        }
    }
    let info = util::probe_edytor(film);
    if !info.get("ok").is_some_and(Dane::prawda) {
        return Err(BladSkryptu::SystemExit(format!(
            "nie mogę odczytać filmu: {}",
            edytor::tekst_sciezki(film)
        )));
    }
    let fps = info
        .get("fps")
        .filter(|x| x.prawda())
        .map(|x| edytor::float_or(Some(x), 30.0))
        .unwrap_or(30.0);
    let w_in = info
        .get("w")
        .filter(|x| x.prawda())
        .map(|x| edytor::float_or(Some(x), 1920.0))
        .unwrap_or(1920.0);
    let h_in = info
        .get("h")
        .filter(|x| x.prawda())
        .map(|x| edytor::float_or(Some(x), 1080.0))
        .unwrap_or(1080.0);
    let (w, h) = edytor::kadr_eksportu(even(w_in), even(h_in));
    let mut best = FPS[0];
    let mut best_d = (best as f64 - fps).abs();
    for &f in FPS.iter().skip(1) {
        let d = (f as f64 - fps).abs();
        if d < best_d {
            best = f;
            best_d = d;
        }
    }
    let out_dane = match info.get("duration") {
        Some(v) if v.prawda() => v.clone(),
        _ => Dane::Int(5),
    };
    let clip = Dane::slownik([
        ("id", Dane::Str(new_id("c"))),
        ("src", Dane::Str(edytor::tekst_sciezki(film))),
        ("kind", Dane::Str("video".to_owned())),
        ("in", Dane::Int(0)),
        ("out", out_dane),
        ("speed", Dane::Int(1)),
        ("volume", Dane::Int(1)),
        ("muted", Dane::Bool(false)),
        ("fit", Dane::Str("contain".to_owned())),
    ]);
    let proj = Dane::slownik([
        ("version", Dane::Int(1)),
        ("format", Dane::Str("orig".to_owned())),
        (
            "canvas",
            Dane::slownik([("w", Dane::Int(w)), ("h", Dane::Int(h)), ("fps", Dane::Int(best))]),
        ),
        ("clips", Dane::List(vec![clip])),
        ("texts", Dane::List(Vec::new())),
        ("audio", Dane::List(Vec::new())),
    ]);
    if let Ok(mut mapa) = PRZED_ZAPISEM.lock() {
        mapa.entry(film.to_path_buf()).or_insert_with(|| Some(proj.clone()));
    }
    Ok(proj)
}

pub(crate) fn save(film: &Path, proj: &mut Dane) -> Result<PathBuf, BladSkryptu> {
    {
        let mut mapa = PRZED_ZAPISEM.lock().unwrap_or_else(|e| e.into_inner());
        if !mapa.contains_key(film) {
            let p = projekt_z_pliku(film);
            mapa.insert(film.to_path_buf(), p);
        }
    }
    let rev = match proj.get("rev") {
        Some(v) if v.prawda() => edytor::int_z_dane(v)?,
        _ => 0,
    } + 1;
    proj.set("rev", Dane::Int(rev));
    proj.set(
        "zmienil",
        Dane::slownik([
            ("kto", Dane::Str("jarvo-wideo".to_owned())),
            ("kiedy", Dane::Float(edytor::czas_teraz())),
        ]),
    );
    let pp = edytor::project_path(film);
    let tekst = edytor::json_dumps(proj, Some(1), false);
    edytor::zapisz_atomowo(&pp, &tekst)?;
    Ok(pp)
}

pub(crate) fn total(proj: &Dane) -> f64 {
    let lay = edytor::layout_clips(&lista_z(proj, "clips"));
    lay.last().map_or(0.0, |x| x.2)
}

/// `layout(clips)` z `jarvo skrypt projekt`: ta sama oś co w edytorze HQ.
#[allow(dead_code)]
pub(crate) fn layout(clips: &[Dane]) -> Vec<(Dane, f64, f64)> {
    edytor::layout_clips(clips)
}

fn reguly_skarbca() -> Result<Vec<String>, BladSkryptu> {
    let skarbiec = match std::env::var("JARVO_KNOWLEDGE_DIR") {
        Ok(s) if !s.is_empty() => sciezka(&s),
        _ => match std::env::var("JARVO_DATA_DIR") {
            Ok(s) if !s.is_empty() => zlacz(&sciezka(&s), "knowledge"),
            _ => PathBuf::from("knowledge"),
        },
    };
    let dir = zlacz(&skarbiec, "orzeczenia");
    let Ok(rd) = fs::read_dir(&dir) else {
        return Ok(Vec::new());
    };
    let mut pliki: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().ends_with(".md"))
                .unwrap_or(false)
        })
        .collect();
    pliki.sort_by_key(|p| edytor::tekst_sciezki(p));
    let mut out = Vec::new();
    for p in pliki {
        let tekst = match przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10) {
            Ok(t) => t,
            Err(Blad::System { .. }) => continue,
            Err(e) => return Err(e.into()),
        };
        for linia in tekst.lines() {
            if linia.starts_with("- ") && linia.contains("(źródło: edytor HQ") {
                let tresc = linia.strip_prefix("- ").unwrap_or(linia);
                let czyste = RE_ZRODLO_SKARBCA.replace_all(tresc, "").into_owned();
                out.push(czyste);
            }
        }
    }
    Ok(out)
}

pub(crate) fn zapisz_zmiane(
    film: &Path,
    op: &str,
    powod: Option<&str>,
    skrypt: &str,
    argv: &[String],
) -> Result<Option<Dane>, BladSkryptu> {
    let p0 = {
        let mut mapa = PRZED_ZAPISEM.lock().unwrap_or_else(|e| e.into_inner());
        mapa.remove(film).flatten()
    };
    let p1 = projekt_z_pliku(film);
    let (Some(p0), Some(p1)) = (p0, p1) else {
        return Ok(None);
    };
    let cytowane: Vec<String> = argv
        .iter()
        .map(|a| jarvo_logika_instalacji::instalator::shlex_quote(a))
        .collect();
    let polecenie = format!("{skrypt} {}", cytowane.join(" "));
    let powod_ok = powod.filter(|s| !s.is_empty());
    let powod_tekst = powod_ok.unwrap_or(polecenie.as_str());
    let mut przerwanie = || -> std::io::Result<()> { Ok(()) };
    let z = edytor::zmiana_dodaj(
        film,
        &p0,
        &p1,
        op,
        powod_tekst,
        "jarvo-wideo",
        &polecenie,
        &mut przerwanie,
    )?;
    if let Some(z) = &z {
        let id = edytor::tekst_opcji(z.get("id"));
        let dopisek = if powod_ok.is_some() {
            ""
        } else {
            " (bez --powod: właściciel widzi samo polecenie)"
        };
        eprintln!("Zmiana {id} czeka na recenzję w edytorze HQ{dopisek}.");
    }
    Ok(z)
}

// ------------------------------------------------------------------ polecenia

const KOLOR_ARGI: [(&str, &str); 4] = [
    ("jasnosc", "brightness"),
    ("kontrast", "contrast"),
    ("nasycenie", "saturation"),
    ("temperatura", "temperature"),
];

fn opis_koloru(k: Option<&Dane>) -> String {
    let k = match edytor::kolor_norm(k) {
        Some(v) => v,
        None => return String::new(),
    };
    let Some(kd) = k.jako_dict() else {
        return String::new();
    };
    fn nazwa_suwaka(x: &str) -> &str {
        match x {
            "brightness" => "jasnosc",
            "contrast" => "kontrast",
            "saturation" => "nasycenie",
            "temperature" => "temperatura",
            _ => x,
        }
    }
    let suw: Vec<String> = edytor::KOLOR_SUWAKI
        .iter()
        .filter_map(|x| {
            kd.get(*x)
                .map(|v| format!("{} {}", nazwa_suwaka(x), plus_int(edytor::int_or(Some(v), 0))))
        })
        .collect();
    let suw = suw.join(", ");
    let lk = kd.get("look");
    let glowny = match lk {
        Some(Dane::Dict(m)) => {
            let nazwa = m.get("nazwa").map(Dane::tekst).unwrap_or_default();
            let sila = edytor::float_or(m.get("sila"), 0.0);
            format!("{} {}", edytor::rdzen_sciezki(Path::new(&nazwa)), py_g(sila))
        }
        Some(v) if v.prawda() => v.tekst(),
        _ => "własny".to_owned(),
    };
    let pierwsza = if suw.is_empty() {
        glowny
    } else {
        format!("{glowny} ({suw})")
    };
    let mut czesci = vec![pierwsza];
    if let Some(ev) = kd.get("ekspozycja") {
        czesci.push(format!("ekspozycja {} EV", plus_g(edytor::float_or(Some(ev), 0.0))));
    }
    let mut inne: Vec<&String> = kd
        .keys()
        .filter(|x| {
            !matches!(x.as_str(), "look" | "ekspozycja" | "wykonczenie") && !edytor::KOLOR_SUWAKI.contains(&x.as_str())
        })
        .collect();
    inne.sort();
    if !inne.is_empty() {
        czesci.push(format!(
            "grade: {}",
            inne.iter().map(|x| x.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    if let Some(w) = kd.get("wykonczenie").filter(|x| x.prawda())
        && let Some(wd) = w.jako_dict()
    {
        let lista: Vec<String> = wd
            .iter()
            .map(|(n, v)| format!("{} {}", n, py_g(edytor::float_or(Some(v), 0.0))))
            .collect();
        czesci.push(format!("wykończenie: {}", lista.join(", ")));
    }
    format!(" · kolor {}", czesci.join("; "))
}

fn wczytaj_grade(s: Option<&str>) -> Result<Dane, BladSkryptu> {
    let Some(s) = s else {
        return Ok(Dane::pusty());
    };
    if s.is_empty() {
        return Ok(Dane::pusty());
    }
    let p = sciezka(s);
    let tekst = if p.is_file() {
        przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?
    } else {
        s.to_owned()
    };
    let mut v = parsuj_json(&tekst)?;
    let grade_wewn = match &v {
        Value::Object(m) => m.get("grade").filter(|g| g.is_object()).cloned(),
        _ => None,
    };
    if let Some(g) = grade_wewn {
        v = g;
    }
    let dane = edytor::dane_z_json(&v);
    Ok(edytor::kolor_norm(Some(&dane)).unwrap_or_else(Dane::pusty))
}

fn kolor_auto(c: &Dane, baza: Option<&Dane>) -> Result<Dane, BladSkryptu> {
    let src = sciezka(&edytor::tekst_opcji(c.get("src")));
    let a = edytor::float_or(c.get("in"), 0.0);
    let b = edytor::float_or(c.get("out"), 0.0);
    let mut baza_map = Map::new();
    if let Some(bd) = baza.and_then(Dane::as_dict) {
        for (k, v) in bd {
            if k != "look" && k != "wykonczenie" {
                baza_map.insert(k.clone(), edytor::json_z_dane(v));
            }
        }
    }
    let stan = crate::Stan {
        plugin_dir: util::kontekst_edytora().katalog,
    };
    let info = kolor_math::info(&stan, &src)?;
    let ts = kolor_math::chwile(
        &info,
        Some(a),
        if b != 0.0 { Some(b) } else { None },
        kolor_math::KLATEK as i64,
    );
    let fr = kolor_math::klatki_info(&stan, &src, &info, &ts, kolor_math::BOK, None)?;
    let (tw, uw) = kolor_math::twarze_z_uwaga(&fr, true);
    if let Some(u) = uw.filter(|s| !s.is_empty()) {
        eprintln!("uwaga: {u}");
    }
    let w = kolor_math::auto(&fr, tw.as_ref(), &baza_map, &stan.plugin_dir).map_err(|err| {
        if err == "brak klatek" {
            traceback("ValueError", "need at least one array to concatenate")
        } else {
            traceback("RuntimeError", err)
        }
    })?;
    for k in &w.kroki {
        let krok = k.get("krok").map(value_tekst).unwrap_or_default();
        let przed = k.get("przed").and_then(Value::as_f64).unwrap_or(0.0);
        let po = k.get("po").and_then(Value::as_f64).unwrap_or(0.0);
        let decyzja = k.get("decyzja").map(value_tekst).unwrap_or_default();
        println!(
            "  auto [{}] {}: {} → {}, {}",
            edytor::tekst_opcji(c.get("id")),
            krok,
            py_g(przed),
            py_g(po),
            decyzja
        );
    }
    let mut wynik = Dane::pusty();
    for (k, v) in &w.grade {
        wynik.set(k, edytor::dane_z_json(v));
    }
    if let Some(bd) = baza.and_then(Dane::as_dict) {
        for (k, v) in bd {
            if k == "look" || k == "wykonczenie" {
                wynik.set(k, v.clone());
            }
        }
    }
    Ok(wynik)
}

fn tlo_nagrania(src: &Path, a: f64, b: f64) -> Option<f64> {
    let od = 0.0f64.max(a - 30.0);
    let cmd = edytor::szum_cmd(src, &ffmpeg_bin(), od, b - od + 30.0);
    let out = Command::new(cmd[0].as_str()).args(&cmd[1..]).output().ok()?;
    if proces::kod(out.status) == 0 {
        edytor::szum_z_logu(&String::from_utf8_lossy(&out.stderr))
    } else {
        None
    }
}

fn element_proj(proj: &Dane, czy_klip: bool, idx: usize) -> Option<&Dane> {
    let klucz = if czy_klip { "clips" } else { "audio" };
    proj.get(klucz)?.jako_lista()?.get(idx)
}

fn element_proj_mut(proj: &mut Dane, czy_klip: bool, idx: usize) -> Result<&mut Dane, BladSkryptu> {
    let klucz = if czy_klip { "clips" } else { "audio" };
    let lista = lista_mut(proj, klucz)?;
    lista
        .get_mut(idx)
        .ok_or_else(|| traceback("IndexError", "list index out of range"))
}

fn cmd_glos(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let wszystkie = arg_flaga(pola, "wszystkie");
    let id_arg = arg_tekst(pola, "id");
    let mut cele: Vec<(bool, usize)> = Vec::new();
    if wszystkie {
        for (i, c) in lista_z(&proj, "clips").iter().enumerate() {
            let kind_ok = match c.get("kind") {
                None => true,
                Some(Dane::Str(s)) => s == "video",
                Some(_) => false,
            };
            let muted = c.get("muted").is_some_and(Dane::prawda);
            if kind_ok && !muted {
                cele.push((true, i));
            }
        }
    } else {
        let Some(id) = id_arg.filter(|s| !s.is_empty()) else {
            return Err(BladSkryptu::SystemExit(
                "podaj id klipu albo audio (z `pokaz`) albo --wszystkie".to_owned(),
            ));
        };
        for (i, c) in lista_z(&proj, "clips").iter().enumerate() {
            if c.get("id").and_then(Dane::as_str) == Some(id.as_str()) {
                cele.push((true, i));
            }
        }
        for (i, m) in lista_z(&proj, "audio").iter().enumerate() {
            if m.get("id").and_then(Dane::as_str) == Some(id.as_str()) {
                cele.push((false, i));
            }
        }
        if cele.is_empty() {
            return Err(BladSkryptu::SystemExit(format!(
                "nie ma klipu ani audio o id {id} (lista: jarvo skrypt projekt pokaz)"
            )));
        }
    }
    let poziom = arg_tekst(pola, "poziom").unwrap_or_else(|| "auto".to_owned());
    let mut tla: HashMap<String, Option<f64>> = HashMap::new();
    for &(czy_klip, idx) in &cele {
        let x_clone = match element_proj(&proj, czy_klip, idx) {
            Some(x) => x.clone(),
            None => continue,
        };
        let id_txt = edytor::tekst_opcji(x_clone.get("id"));
        let src_str = edytor::tekst_opcji(x_clone.get("src"));
        let src_opt = resolve(&src_str);
        let ma_audio = src_opt
            .as_ref()
            .is_some_and(|s| util::probe_edytor(s).get("audio").is_some_and(Dane::prawda));
        if !ma_audio {
            println!("[{id_txt}] bez dźwięku: pomijam");
            continue;
        }
        let src = src_opt.unwrap_or_else(|| PathBuf::from(""));
        if poziom == "brak" {
            element_proj_mut(&mut proj, czy_klip, idx)?.usun("voice");
            println!("[{id_txt}] czysty głos: wyłączony");
            continue;
        }
        let klucz_tla = edytor::tekst_sciezki(&src);
        if !tla.contains_key(&klucz_tla) {
            let tlo = tlo_nagrania(
                &src,
                edytor::float_or(x_clone.get("in"), 0.0),
                edytor::float_or(x_clone.get("out"), 0.0),
            );
            tla.insert(klucz_tla.clone(), tlo);
        }
        let tlo = tla.get(&klucz_tla).copied().flatten();
        let voice = if poziom == "auto" {
            edytor::glos_auto(tlo)
        } else {
            poziom.clone()
        };
        element_proj_mut(&mut proj, czy_klip, idx)?.set("voice", Dane::Str(voice.clone()));
        let dopisek = match tlo {
            Some(t) => format!(" (tło nagrania {t:.0} dB)"),
            None => " (tła nie udało się zmierzyć)".to_owned(),
        };
        println!("[{id_txt}] czysty głos: {voice}{dopisek}");
    }
    save(film, &mut proj)?;
    if arg_flaga(pola, "probka") {
        let mut znaleziony: Option<(bool, usize)> = None;
        for &(czy_klip, idx) in &cele {
            if element_proj(&proj, czy_klip, idx)
                .and_then(|x| x.get("voice"))
                .is_some_and(Dane::prawda)
            {
                znaleziony = Some((czy_klip, idx));
                break;
            }
        }
        let Some((czy_klip, idx)) = znaleziony else {
            return Err(BladSkryptu::SystemExit(
                "--probka: żaden element nie ma czystego głosu".to_owned(),
            ));
        };
        let x = element_proj(&proj, czy_klip, idx).cloned().unwrap_or_else(Dane::pusty);
        let src_str = edytor::tekst_opcji(x.get("src"));
        let src = resolve(&src_str).unwrap_or_else(|| PathBuf::from("None"));
        let id_txt = edytor::tekst_opcji(x.get("id"));
        let out = edytor::z_nazwa(film, &format!("{}.glos-{id_txt}.mp3", edytor::rdzen_sciezki(film)));
        let in_c = edytor::float_or(x.get("in"), 0.0);
        let d = 8.0f64.min(edytor::float_or(x.get("out"), 0.0) - in_c);
        let voice = x.get("voice").and_then(Dane::as_str);
        let tlo = tla.get(&edytor::tekst_sciezki(&src)).copied().flatten();
        let cmd = edytor::glos_probka_cmd(&src, in_c, d, voice, tlo, &out, &ffmpeg_bin());
        let r = uruchom_capture(&cmd)?;
        if proces::kod(r.status) != 0 {
            return Err(BladSkryptu::SystemExit(format!(
                "próbka się nie udała: {}",
                ogon_znakow(system::py_strip(&String::from_utf8_lossy(&r.stderr)), 300)
            )));
        }
        println!(
            "Próbka {d:.0} s po czyszczeniu (do odsłuchu dla właściciela): {}",
            edytor::tekst_sciezki(&out)
        );
        println!("MEDIA:{}", edytor::tekst_sciezki(&out));
    }
    Ok(0)
}

fn kolor_podglad(film: &Path, c: &Dane) -> Result<PathBuf, BladSkryptu> {
    let out = edytor::z_nazwa(
        film,
        &format!(
            "{}-kolor-{}.jpg",
            edytor::rdzen_sciezki(film),
            edytor::tekst_opcji(c.get("id"))
        ),
    );
    let ctx = util::kontekst_edytora();
    let kol = edytor::kolor_filter(c.get("color"), "k", 540, &ctx)?;
    let kol = if kol.is_empty() { "null".to_owned() } else { kol };
    let src_str = edytor::tekst_opcji(c.get("src"));
    let src = sciezka(&src_str);
    let sdr = match util::probe_edytor(&src).get("sdr") {
        Some(Dane::Str(s)) => s.clone(),
        _ => String::new(),
    };
    let t = (edytor::float_or(c.get("in"), 0.0) + edytor::float_or(c.get("out"), 0.0)) / 2.0;
    let mut cmd: Vec<String> = vec![
        ffmpeg_bin(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
    ];
    if edytor::media_kind(&src) != Some("image") {
        cmd.push("-ss".to_owned());
        cmd.push(format!("{t:.3}"));
    }
    let sdr_czesc = if sdr.is_empty() {
        String::new()
    } else {
        format!("{sdr},")
    };
    cmd.extend([
        "-i".to_owned(),
        src_str,
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-filter_complex".to_owned(),
        format!("[0:v]scale=-2:540,{sdr_czesc}format=rgb24,split[a][b];[b]{kol},format=rgb24[k];[a][k]hstack"),
        "-q:v".to_owned(),
        "3".to_owned(),
        edytor::tekst_sciezki(&out),
    ]);
    let r = uruchom_capture(&cmd)?;
    if proces::kod(r.status) != 0 {
        return Err(BladSkryptu::SystemExit(format!(
            "podgląd koloru: {}",
            ogon_znakow(system::py_strip(&String::from_utf8_lossy(&r.stderr)), 300)
        )));
    }
    Ok(out)
}

fn cmd_kolor(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let clip_count = lista_z(&proj, "clips").len();
    let wszystkie = arg_flaga(pola, "wszystkie");
    let id_arg = arg_tekst(pola, "id");
    let cele: Vec<usize> = if wszystkie {
        (0..clip_count).collect()
    } else {
        let Some(id) = id_arg.filter(|s| !s.is_empty()) else {
            return Err(BladSkryptu::SystemExit(
                "podaj id klipu (z `pokaz`) albo --wszystkie".to_owned(),
            ));
        };
        let clips = lista_z(&proj, "clips");
        match clips
            .iter()
            .position(|x| x.get("id").and_then(Dane::as_str) == Some(id.as_str()))
        {
            Some(i) => vec![i],
            None => {
                return Err(BladSkryptu::SystemExit(format!(
                    "nie ma klipu o id {id} (lista: jarvo skrypt projekt pokaz)"
                )));
            }
        }
    };
    let mut zmiany: Vec<(&str, Dane)> = Vec::new();
    for (arg, key) in KOLOR_ARGI {
        if let Some(v) = arg_i64(pola, arg) {
            zmiany.push((key, Dane::Int(v)));
        }
    }
    let styl_opt = arg_tekst(pola, "styl").filter(|s| !s.is_empty());
    let look_opt = arg_tekst(pola, "look").filter(|s| !s.is_empty());
    if styl_opt.is_some() && look_opt.is_some() {
        return Err(BladSkryptu::SystemExit(
            "podaj --styl albo --look: klip ma jeden look".to_owned(),
        ));
    }
    let ctx = util::kontekst_edytora();
    if let Some(look) = &look_opt
        && edytor::kolor_look_plik(look, &ctx).is_none()
    {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma looku {} (lista: jarvo skrypt kolor look lista)",
            system::repr_napisu(look)
        )));
    }
    let grade: Option<Dane> = match arg_tekst(pola, "grade").filter(|s| !s.is_empty()) {
        Some(g) => Some(wczytaj_grade(Some(g.as_str()))?),
        None => None,
    };
    let auto = arg_flaga(pola, "auto");
    let usun = arg_flaga(pola, "usun");
    let sila = arg_f64(pola, "sila");
    {
        let clips = lista_mut(&mut proj, "clips")?;
        for &idx in &cele {
            let c = &mut clips[idx];
            if usun {
                c.usun("color");
                continue;
            }
            let mut kol = match &grade {
                Some(g) => g.clone(),
                None => slownik_z(c.get("color")),
            };
            if let Some(styl) = &styl_opt {
                kol = if styl == "brak" {
                    Dane::pusty()
                } else {
                    let mut k = Dane::pusty();
                    k.set("look", Dane::Str(styl.clone()));
                    scal(&mut k, &edytor::kolor_domyslne(styl));
                    k
                };
            }
            if auto {
                let nowy = kolor_auto(c, Some(&kol))?;
                kol = nowy;
            }
            for (k, v) in &zmiany {
                kol.set(k, v.clone());
            }
            let kol = if let Some(look) = &look_opt {
                edytor::kolor_z_lookiem(Some(&kol), look, sila, &ctx)
            } else {
                edytor::kolor_norm(Some(&kol)).unwrap_or_else(Dane::pusty)
            };
            if kol.prawda() {
                c.set("color", kol);
            } else {
                c.usun("color");
            }
        }
    }
    save(film, &mut proj)?;
    let clips = lista_z(&proj, "clips");
    for &idx in &cele {
        let c = &clips[idx];
        let opis = opis_koloru(c.get("color"));
        let czesc = opis.strip_prefix(" · kolor ").unwrap_or("");
        let czesc = if czesc.is_empty() { "bez korekty" } else { czesc };
        println!("Kolor [{}]: {czesc}", edytor::tekst_opcji(c.get("id")));
    }
    if arg_flaga(pola, "podglad") {
        let Some(&pierwszy) = cele.first() else {
            return Err(traceback("IndexError", "list index out of range"));
        };
        let c = &clips[pierwszy];
        let out = kolor_podglad(film, c)?;
        println!(
            "Przed | po (klatka ze środka klipu {}): {}",
            edytor::tekst_opcji(c.get("id")),
            edytor::tekst_sciezki(&out)
        );
        println!("MEDIA:{}", edytor::tekst_sciezki(&out));
    }
    Ok(0)
}

fn opis_zaniku(x: &Dane) -> String {
    let mut out = String::new();
    if let Some(v) = x.get("fadeIn").filter(|v| v.prawda()) {
        out.push_str(&format!(" · narastanie {:.1} s", edytor::float_or(Some(v), 0.0)));
    }
    if let Some(v) = x.get("fadeOut").filter(|v| v.prawda()) {
        out.push_str(&format!(" · wyciszanie {:.1} s", edytor::float_or(Some(v), 0.0)));
    }
    out
}

fn cmd_pokaz(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let proj = load(film)?;
    let pp = edytor::project_path(film);
    let exists = pp.is_file();
    println!(
        "Projekt: {}",
        if exists {
            edytor::tekst_sciezki(&pp)
        } else {
            "(jeszcze nie ma: sam film)".to_owned()
        }
    );
    let cv = proj.get("canvas").cloned().unwrap_or_else(Dane::pusty);
    println!(
        "Kadr {}×{} @ {} fps · długość {:.2} s",
        edytor::tekst_opcji(cv.get("w")),
        edytor::tekst_opcji(cv.get("h")),
        edytor::tekst_opcji(cv.get("fps")),
        total(&proj)
    );
    println!("Klipy (ścieżka główna, jeden za drugim):");
    let strona = proj
        .get("zKodu")
        .and_then(|z| z.get("strona"))
        .and_then(|s| s.get("plik"))
        .filter(|x| x.prawda())
        .map(Dane::tekst);
    if let Some(strona) = strona {
        println!("  (obraz ze strony {strona}; „strona od–do” = odcinek jej osi, popraw-ujecie renderuje tylko go)");
    }
    let clips = lista_z(&proj, "clips");
    let fps = edytor::int_or(cv.get("fps"), 30);
    let trs = edytor::przejscia_osi(&clips, fps);
    let lay = edytor::layout_clips(&clips);
    for (i, ((c, s, e), tr)) in lay.iter().zip(trs.iter()).enumerate() {
        let s = *s;
        let e = *e;
        let zs = edytor::zakres_strony(&proj, c);
        let mut extra = String::new();
        if c.get("speed").is_some_and(|v| !v.rownosc(&Dane::Int(1))) {
            extra.push_str(&format!(
                " · tempo {}×",
                c.get("speed").map(Dane::tekst).unwrap_or_else(|| "1".to_owned())
            ));
        }
        if c.get("muted").is_some_and(Dane::prawda) {
            extra.push_str(" · wyciszony");
        }
        if c.get("volume").is_some_and(|v| !v.rownosc(&Dane::Int(1))) {
            extra.push_str(&format!(" · głośność {:.2}", edytor::float_or(c.get("volume"), 1.0)));
        }
        if let Some(voice) = c.get("voice").filter(|v| v.prawda()) {
            extra.push_str(&format!(" · czysty głos {}", voice.tekst()));
        }
        if let Some((a, b)) = zs {
            extra.push_str(&format!(" · strona {a:.2}–{b:.2}"));
        }
        let src_name = edytor::nazwa_sciezki(&sciezka(&edytor::tekst_opcji(c.get("src"))));
        println!(
            "  [{}] {s:6.2}–{e:6.2}  {src_name} (źródło {:.2}–{:.2}){extra}{}{}",
            edytor::tekst_opcji(c.get("id")),
            edytor::float_or(c.get("in"), 0.0),
            edytor::float_or(c.get("out"), 0.0),
            opis_zaniku(c),
            opis_koloru(c.get("color"))
        );
        if let Some(tr) = tr.as_ref() {
            let d = edytor::float_or(tr.get("d"), 0.0);
            println!(
                "      ↳ przejście {} {d:.2} s ({:.2}–{:.2})",
                edytor::tekst_opcji(tr.get("type")),
                e - d / 2.0,
                e + d / 2.0
            );
        } else if c.get("transition").is_some_and(Dane::prawda) && i + 1 != clips.len() {
            let typ = c
                .get("transition")
                .and_then(|t| t.get("type"))
                .map(Dane::tekst)
                .unwrap_or_else(|| "None".to_owned());
            println!("      ↳ przejście {typ}: klipy za krótkie, zostaje zwykłe cięcie");
        }
    }
    if proj.get("texts").is_some_and(Dane::prawda) {
        println!("Napisy i teksty:");
    } else {
        println!("Napisy i teksty: brak");
    }
    for x in lista_z(&proj, "texts") {
        let rodzaj = if x.get("cap").is_some_and(Dane::prawda) {
            "napis"
        } else {
            "tekst"
        };
        let tekst = match x.get("text") {
            Some(v) => v.repr(),
            None => system::repr_napisu(""),
        };
        println!(
            "  [{}] {:6.2}–{:6.2}  {rodzaj}: {tekst}",
            edytor::tekst_opcji(x.get("id")),
            edytor::float_or(x.get("start"), 0.0),
            edytor::float_or(x.get("end"), 0.0)
        );
    }
    let typo = edytor::normalize_typo(proj.get("typo"), total(&proj));
    let bloki = lista_z(&typo, "bloki");
    if !bloki.is_empty() {
        println!(
            "Typografia: {} bloków, motyw {} (szczegóły: jarvo skrypt typografia pokaz)",
            bloki.len(),
            edytor::tekst_opcji(typo.get("motyw"))
        );
    }
    if proj.get("audio").is_some_and(Dane::prawda) {
        println!("Audio:");
    } else {
        println!("Audio: brak");
    }
    if proj.get("audio").is_some_and(Dane::prawda) {
        let sc = edytor::sciszanie_norm(proj.get("sciszanie"));
        let stan = match sc {
            Some(sc) => format!("ściszana o {} dB", py_g(edytor::float_or(sc.get("db"), 14.0))),
            None => "bez ściszania".to_owned(),
        };
        println!("  muzyka pod mową: {stan} (jarvo skrypt projekt sciszanie)");
    }
    for m in lista_z(&proj, "audio") {
        let d = edytor::float_or(m.get("out"), 0.0) - edytor::float_or(m.get("in"), 0.0);
        let src_path = sciezka(&edytor::tekst_opcji(m.get("src")));
        let nazwa = edytor::nazwa_sciezki(&src_path);
        let opis_src = match m.get("label").filter(|v| v.prawda()) {
            Some(label) => format!("{} ({nazwa})", label.tekst()),
            None => nazwa.clone(),
        };
        let rola = edytor::rola_audio(&m, &src_path, d);
        let mut linia = format!(
            "  [{}] od {:6.2} przez {d:.2} s  {opis_src} · {rola} · głośność {:.2}{}",
            edytor::tekst_opcji(m.get("id")),
            edytor::float_or(m.get("start"), 0.0),
            edytor::float_or(m.get("volume"), 1.0),
            opis_zaniku(&m)
        );
        if let Some(voice) = m.get("voice").filter(|v| v.prawda()) {
            linia.push_str(&format!(" · czysty głos {}", voice.tekst()));
        }
        if m.get("linked").is_some_and(Dane::prawda) {
            linia.push_str(" · przypięte do obrazu");
        }
        println!("{linia}");
    }
    let mut notes: Vec<Dane> = lista_z(&proj, "notes")
        .into_iter()
        .filter(|n| n.jako_dict().is_some())
        .collect();
    notes.sort_by(|a, b| {
        let ta = match a.get("t") {
            Some(v) if v.prawda() => edytor::float_z_dane(v).unwrap_or(0.0),
            _ => 0.0,
        };
        let tb = match b.get("t") {
            Some(v) if v.prawda() => edytor::float_z_dane(v).unwrap_or(0.0),
            _ => 0.0,
        };
        ta.partial_cmp(&tb).unwrap_or(std::cmp::Ordering::Equal)
    });
    if !notes.is_empty() {
        let otwarte = notes
            .iter()
            .filter(|n| !n.get("done").is_some_and(Dane::prawda))
            .count();
        println!("Uwagi właściciela ({otwarte} otwartych z {}; czas osi):", notes.len());
        for n in &notes {
            let stan = if n.get("done").is_some_and(Dane::prawda) {
                let odp = match n.get("odp").filter(|v| v.prawda()) {
                    Some(v) => v.tekst(),
                    None => "zrobione".to_owned(),
                };
                format!("✓ {odp}")
            } else {
                "OTWARTA".to_owned()
            };
            let kadr = match n.get("img").filter(|v| v.prawda()) {
                Some(v) => format!(" · kadr {}", v.tekst()),
                None => String::new(),
            };
            let tekst = match n.get("text").filter(|v| v.prawda()) {
                Some(v) => v.repr(),
                None => system::repr_napisu("(kadr)"),
            };
            println!(
                "  [{}] {:6.2}  {tekst}{kadr} · {stan}",
                edytor::tekst_opcji(n.get("id")),
                edytor::float_or(n.get("t"), 0.0)
            );
        }
    }
    let zmiany = edytor::zmiany_wczytaj(film);
    if !zmiany.is_empty() {
        let czeka = zmiany
            .iter()
            .filter(|z| z.get("status").and_then(Dane::as_str) == Some("czeka"))
            .count();
        println!(
            "Recenzja Twoich zmian w edytorze HQ ({czeka} czeka z {}):",
            zmiany.len()
        );
        let start = zmiany.len().saturating_sub(12);
        for z in &zmiany[start..] {
            let stan = match z.get("status").and_then(Dane::as_str).unwrap_or("") {
                "czeka" => "czeka",
                "zostawiona" => "zostawiona",
                "odrzucona" => "ODRZUCONA",
                "poprawka" => "DO POPRAWY",
                _ => "?",
            };
            let nota = match z.get("notatka").filter(|v| v.prawda()) {
                Some(v) => format!(": {}", v.tekst()),
                None => String::new(),
            };
            println!(
                "  [{}] {:6.2}–{:6.2}  {} „{}” · {stan}{nota}",
                edytor::tekst_opcji(z.get("id")),
                edytor::float_or(z.get("od"), 0.0),
                edytor::float_or(z.get("do"), 0.0),
                edytor::tekst_opcji(z.get("op")),
                edytor::tekst_opcji(z.get("powod"))
            );
        }
    }
    let reguly = edytor::z_nazwa(film, edytor::RECENZJA_REGULY);
    if reguly.is_file() {
        let tekst = przenosne::czytaj_tekst(&reguly, Kodowanie::Utf8, 10)?;
        let linie: Vec<&str> = tekst.lines().filter(|x| x.starts_with("- ")).collect();
        println!(
            "Reguły z recenzji tego filmu ({}; nie powtarzaj tych zmian, „×N” = tyle razy):",
            edytor::tekst_sciezki(&reguly)
        );
        let start = linie.len().saturating_sub(20);
        for x in &linie[start..] {
            println!("  {}", x.strip_prefix("- ").unwrap_or(*x));
        }
    }
    let wszystkie = reguly_skarbca()?;
    if !wszystkie.is_empty() {
        println!(
            "Reguły z recenzji we wszystkich filmach (moje orzeczenia w skarbcu, {}):",
            wszystkie.len()
        );
        let start = wszystkie.len().saturating_sub(20);
        for x in &wszystkie[start..] {
            println!("  {x}");
        }
    }
    if arg_flaga(pola, "json") {
        println!("{}", edytor::json_dumps(&proj, Some(1), false));
    }
    Ok(0)
}

fn cmd_uwaga(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let id = arg_tekst_wymagany(pola, "id")?;
    if proj.get("notes").is_none_or(|v| !v.prawda()) {
        proj.set("notes", Dane::List(Vec::new()));
    }
    let notes = lista_mut(&mut proj, "notes")?;
    let idx = notes
        .iter()
        .position(|n| n.jako_dict().is_some() && n.get("id").and_then(Dane::as_str) == Some(id.as_str()));
    let Some(idx) = idx else {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma uwagi o id {id} (lista: jarvo skrypt projekt pokaz)"
        )));
    };
    let zrobione = arg_tekst(pola, "zrobione");
    let odrzuc = arg_tekst(pola, "odrzuc");
    let raw = zrobione
        .as_deref()
        .filter(|s| !s.is_empty())
        .or_else(|| odrzuc.as_deref().filter(|s| !s.is_empty()))
        .unwrap_or("");
    let odp = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    if odp.chars().count() < 8 {
        return Err(BladSkryptu::SystemExit(
            "opisz konkretnie, co zmieniłeś albo dlaczego nie (co najmniej 8 znaków)".to_owned(),
        ));
    }
    let prefix = if zrobione.as_deref().is_some_and(|s| !s.is_empty()) {
        ""
    } else {
        "odrzucona: "
    };
    let note = &mut notes[idx];
    note.set("done", Dane::Bool(true));
    note.set("odp", Dane::Str(format!("{prefix}{odp}")));
    note.set("kto", Dane::Str("jarvo-wideo".to_owned()));
    note.set("kiedy", Dane::Float(edytor::czas_teraz()));
    let left = notes
        .iter()
        .filter(|n| n.jako_dict().is_some() && !n.get("done").is_some_and(Dane::prawda))
        .count();
    save(film, &mut proj)?;
    println!("Uwaga {id} zamknięta. Otwarte: {left}.");
    Ok(0)
}

struct ZanikArg {
    narastanie: Option<f64>,
    wyciszanie: Option<f64>,
}

fn zanik_arg_z_pola(pola: &Map<String, Value>) -> ZanikArg {
    ZanikArg {
        narastanie: arg_f64(pola, "narastanie"),
        wyciszanie: arg_f64(pola, "wyciszanie"),
    }
}

fn zanik_z_arg(a: &ZanikArg, d: f64, old: Option<&Dane>) -> Result<Vec<(&'static str, f64)>, BladSkryptu> {
    let mut out = Vec::new();
    for (key, argval) in [("fadeIn", a.narastanie), ("fadeOut", a.wyciszanie)] {
        let v_dane = match argval {
            Some(v) => Some(Dane::Float(v)),
            None => old.and_then(|o| o.get(key)).cloned(),
        };
        let v = match v_dane {
            Some(x) if x.prawda() => Some(edytor::float_z_dane(&x)?),
            _ => None,
        };
        if let Some(v) = v {
            let lim = 0.0f64.max(v.min(edytor::ZANIK_MAX).min(d / 2.0));
            out.push((key, edytor::zaokraglij(lim, 2)));
        }
    }
    Ok(out)
}

fn rola_z_vad(src: &Path, od: f64) -> Option<String> {
    let stt = match edytor::tools().get("stt") {
        Some(Dane::Str(s)) if !s.is_empty() => s.clone(),
        _ => return None,
    };
    let cmd_vec = edytor::vad_cmd(src, od, &stt);
    let program = cmd_vec.first()?.clone();
    let mut cmd = Command::new(program.as_str());
    cmd.args(&cmd_vec[1..]);
    let out = uruchom_z_limitem(cmd, &program, Duration::from_secs(300)).ok()?;
    if proces::kod(out.status) != 0 {
        return None;
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let linia = stdout.trim().lines().last()?.to_owned();
    let v = parsuj_json(&linia).ok()?;
    let dane = edytor::dane_z_json(&v);
    Some(edytor::rola_z_vad(&dane))
}

fn cmd_dodaj_audio(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let plik = arg_tekst_wymagany(pola, "plik")?;
    let Some(src) = resolve(&plik) else {
        return Err(BladSkryptu::SystemExit(format!("to nie plik audio: {plik}")));
    };
    if !matches!(edytor::media_kind(&src), Some("audio") | Some("video")) {
        return Err(BladSkryptu::SystemExit(format!("to nie plik audio: {plik}")));
    }
    let dur = match util::probe_edytor(&src).get("duration") {
        Some(v) if v.prawda() => edytor::float_or(Some(v), 0.0),
        _ => 0.0,
    };
    let od = match arg_f64(pola, "od") {
        Some(v) if v != 0.0 => v,
        _ => 0.0,
    };
    let do_ = arg_f64(pola, "do").unwrap_or(dur);
    if do_ - od <= 0.05 {
        return Err(BladSkryptu::SystemExit(
            "pusty fragment audio (sprawdź --od/--do)".to_owned(),
        ));
    }
    let start = arg_f64_lub(pola, "start", 0.0);
    let glosnosc = arg_f64_lub(pola, "glosnosc", 1.0);
    let zanik = zanik_arg_z_pola(pola);
    let mut item = Dane::pusty();
    item.set("id", Dane::Str(new_id("a")));
    item.set("src", Dane::Str(edytor::tekst_sciezki(&src)));
    item.set("start", Dane::Float(0.0f64.max(start)));
    item.set("in", Dane::Float(od));
    item.set("out", Dane::Float(do_));
    item.set("volume", Dane::Float(0.0f64.max(2.0f64.min(glosnosc))));
    for (k, v) in zanik_z_arg(&zanik, do_ - od, None)? {
        item.set(k, Dane::Float(v));
    }
    if edytor::rola_niepewna(&item, &src, do_ - od)
        && let Some(rola) = rola_z_vad(&src, od)
    {
        item.set("rola", Dane::Str(rola));
    }
    let id_out = edytor::tekst_opcji(item.get("id"));
    let start_out = edytor::float_or(item.get("start"), 0.0);
    let rola_out = item.get("rola").and_then(Dane::as_str).map(str::to_owned);
    lista_mut(&mut proj, "audio")?.push(item);
    if arg_flaga(pola, "wycisz_film") {
        for c in lista_mut(&mut proj, "clips")? {
            c.set("muted", Dane::Bool(true));
        }
    }
    save(film, &mut proj)?;
    let dopisek = match rola_out {
        Some(r) => format!(" · rola {r} (VAD)"),
        None => String::new(),
    };
    println!(
        "Dodano audio [{id_out}] {} od {start_out:.2} s ({:.2} s){dopisek}",
        edytor::nazwa_sciezki(&src),
        do_ - od
    );
    Ok(0)
}

fn cmd_dzwiek(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let id = arg_tekst_wymagany(pola, "id")?;
    let lay = edytor::layout_clips(&lista_z(&proj, "clips"));
    let mut czy_klip = false;
    let mut idx: Option<usize> = None;
    if let Some(i) = lista_z(&proj, "clips")
        .iter()
        .position(|c| c.get("id").and_then(Dane::as_str) == Some(id.as_str()))
    {
        czy_klip = true;
        idx = Some(i);
    } else if let Some(i) = lista_z(&proj, "audio")
        .iter()
        .position(|m| m.get("id").and_then(Dane::as_str) == Some(id.as_str()))
    {
        idx = Some(i);
    }
    let Some(idx) = idx else {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma klipu ani audio o id {id} (lista: jarvo skrypt projekt pokaz)"
        )));
    };
    let d = if czy_klip {
        lay.iter()
            .rev()
            .find(|(c, _, _)| c.get("id").and_then(Dane::as_str) == Some(id.as_str()))
            .map(|(_, s, e)| *e - *s)
            .unwrap_or(0.0)
    } else {
        let x = element_proj(&proj, false, idx).cloned().unwrap_or_else(Dane::pusty);
        let dl = edytor::float_or(x.get("out"), 0.0) - edytor::float_or(x.get("in"), 0.0);
        0.0f64.max(dl.min(total(&proj) - edytor::float_or(x.get("start"), 0.0)))
    };
    if let Some(g) = arg_f64(pola, "glosnosc") {
        element_proj_mut(&mut proj, czy_klip, idx)?
            .set("volume", Dane::Float(edytor::zaokraglij(0.0f64.max(2.0f64.min(g)), 3)));
    }
    let wycisz = arg_flaga(pola, "wycisz");
    let wlacz = arg_flaga(pola, "wlacz");
    if wycisz || wlacz {
        let x = element_proj_mut(&mut proj, czy_klip, idx)?;
        if !czy_klip && !x.ma_klucz("muted") {
            return Err(BladSkryptu::SystemExit(
                "--wycisz/--wlacz dotyczy klipu; audio wyciszasz --glosnosc 0".to_owned(),
            ));
        }
        x.set("muted", Dane::Bool(wycisz));
    }
    if arg_flaga(pola, "przypnij") || arg_flaga(pola, "odlacz") {
        if czy_klip {
            return Err(BladSkryptu::SystemExit(
                "--przypnij/--odlacz dotyczy elementu audio (dźwięk klipu i tak idzie z klipem)".to_owned(),
            ));
        }
        element_proj_mut(&mut proj, czy_klip, idx)?.set("linked", Dane::Bool(arg_flaga(pola, "przypnij")));
    }
    if let Some(rola) = arg_tekst(pola, "rola").filter(|s| !s.is_empty()) {
        if czy_klip {
            return Err(BladSkryptu::SystemExit(
                "--rola dotyczy elementu audio (dźwięk klipu to zawsze mowa)".to_owned(),
            ));
        }
        element_proj_mut(&mut proj, czy_klip, idx)?.set("rola", Dane::Str(rola));
    }
    for (arg, key) in [("narastanie", "fadeIn"), ("wyciszanie", "fadeOut")] {
        if matches!(arg_f64(pola, arg), Some(v) if v == 0.0) {
            element_proj_mut(&mut proj, czy_klip, idx)?.usun(key);
        }
    }
    let zanik = zanik_arg_z_pola(pola);
    let x_old = element_proj(&proj, czy_klip, idx).cloned().unwrap_or_else(Dane::pusty);
    let zmiany = zanik_z_arg(&zanik, d, Some(&x_old))?;
    for (k, v) in zmiany {
        element_proj_mut(&mut proj, czy_klip, idx)?.set(k, Dane::Float(v));
    }
    let x = element_proj(&proj, czy_klip, idx).cloned().unwrap_or_else(Dane::pusty);
    let volume = edytor::float_or(x.get("volume"), 1.0);
    let muted = x.get("muted").is_some_and(Dane::prawda);
    let opis = opis_zaniku(&x);
    let linked = x.get("linked").is_some_and(Dane::prawda);
    let rola_txt = x.get("rola").filter(|v| v.prawda()).map(Dane::tekst);
    save(film, &mut proj)?;
    let mut linia = format!(
        "[{id}] głośność {volume:.2}{}{opis}",
        if muted { " · wyciszony" } else { "" }
    );
    if linked {
        linia.push_str(" · przypięte do obrazu");
    }
    if let Some(r) = rola_txt {
        linia.push_str(&format!(" · rola {r}"));
    }
    println!("{linia}");
    Ok(0)
}

fn cmd_sciszanie(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let mut sc = slownik_z(proj.get("sciszanie"));
    if arg_flaga(pola, "wylacz") || arg_flaga(pola, "wlacz") {
        sc.set("wlacz", Dane::Bool(arg_flaga(pola, "wlacz")));
    }
    if let Some(sila) = arg_f64(pola, "sila") {
        let db = edytor::zaokraglij(edytor::SCISZANIE_ZAKRES.0.max(edytor::SCISZANIE_ZAKRES.1.min(sila)), 1);
        sc.set("db", Dane::Float(db));
    }
    proj.set("sciszanie", sc.clone());
    save(film, &mut proj)?;
    match edytor::sciszanie_norm(Some(&sc)) {
        Some(n) => println!(
            "Muzyka pod mową: ściszana o {} dB, wraca w pauzach.",
            py_g(edytor::float_or(n.get("db"), 14.0))
        ),
        None => println!("Muzyka pod mową: bez ściszania."),
    }
    Ok(0)
}

fn kroje_napisow() -> Result<Vec<(String, String, String)>, BladSkryptu> {
    let js = match napisy_js_path() {
        Some(p) => przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?,
        None => String::new(),
    };
    let lista = match js.find("const ED_FONTS") {
        Some(start) => {
            let reszta = &js[start..];
            let koniec = reszta.find("];").unwrap_or_else(|| reszta.len().saturating_sub(1));
            &reszta[..koniec]
        }
        None => "",
    };
    let mut out = Vec::new();
    for caps in RE_ED_FONTS.captures_iter(lista) {
        let css = caps.get(1).map(|m| m.as_str().to_owned()).unwrap_or_default();
        let nazwa = caps.get(2).map(|m| m.as_str().to_owned()).unwrap_or_default();
        let grupa = caps.get(3).map(|m| m.as_str().to_owned()).unwrap_or_default();
        out.push((css, nazwa, grupa));
    }
    Ok(out)
}

fn napisy_js_path() -> Option<PathBuf> {
    napisy_js()
}

fn casefold(s: &str) -> String {
    s.to_lowercase().replace('ß', "ss")
}

fn kroj_z_nazwy(nazwa: Option<&str>) -> Result<Option<String>, BladSkryptu> {
    let Some(nazwa) = nazwa else {
        return Ok(None);
    };
    let lista = kroje_napisow()?;
    let n = casefold(system::py_strip(nazwa).trim_matches(|c| c == '\'' || c == '"'));
    for (css, nazwa_ed, _g) in &lista {
        let rodzina = css
            .split(',')
            .next()
            .unwrap_or(css.as_str())
            .trim_matches(|c| c == '\'' || c == '"' || c == ' ');
        if n == casefold(nazwa_ed) || n == casefold(rodzina) {
            return Ok(Some(css.clone()));
        }
    }
    let nazwy: Vec<&str> = lista.iter().map(|(_, n, _)| n.as_str()).collect();
    Err(BladSkryptu::SystemExit(format!(
        "nie ma kroju „{nazwa}”; są: {}",
        nazwy.join(", ")
    )))
}

fn cmd_dodaj_tekst(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let t = total(&proj);
    let start = arg_f64(pola, "start").ok_or_else(|| traceback("KeyError", "'start'"))?;
    let koniec = arg_f64(pola, "koniec").ok_or_else(|| traceback("KeyError", "'koniec'"))?;
    if !(0.0 <= start && start < koniec) || start >= t {
        return Err(BladSkryptu::SystemExit(format!("zły czas napisu (film ma {t:.2} s)")));
    }
    let tekst = arg_tekst_wymagany(pola, "tekst")?;
    let napis = arg_flaga(pola, "napis");
    let mut x = if napis { cap_default() } else { tekst_default() };
    scal(&mut x, &pion(&proj));
    x.set("id", Dane::Str(new_id("t")));
    x.set("text", Dane::Str(tekst.clone()));
    x.set("start", Dane::Float(start));
    x.set("end", Dane::Float(koniec.min(t)));
    let kroj_val = match arg_tekst(pola, "kroj") {
        Some(k) => Some(kroj_z_nazwy(Some(k.as_str()))?),
        None => None,
    };
    let mut opcjonalne: Vec<(&str, Option<Dane>)> = Vec::new();
    if let Some(v) = arg_tekst(pola, "styl") {
        opcjonalne.push(("style", Some(Dane::Str(v))));
    }
    if let Some(v) = arg_f64(pola, "y") {
        opcjonalne.push(("y", Some(Dane::Float(v))));
    }
    if let Some(v) = arg_f64(pola, "rozmiar") {
        opcjonalne.push(("size", Some(Dane::Float(v))));
    }
    if let Some(v) = arg_tekst(pola, "kolor") {
        opcjonalne.push(("color", Some(Dane::Str(v))));
    }
    if let Some(v) = arg_tekst(pola, "tlo") {
        opcjonalne.push(("bg", Some(Dane::Str(v))));
    }
    if let Some(Some(v)) = kroj_val {
        opcjonalne.push(("font", Some(Dane::Str(v))));
    }
    for (k, v) in opcjonalne {
        if let Some(v) = v {
            x.set(k, v);
        }
    }
    if napis {
        x.set("cap", Dane::Bool(true));
    }
    let id_out = edytor::tekst_opcji(x.get("id"));
    let start_out = edytor::float_or(x.get("start"), 0.0);
    let end_out = edytor::float_or(x.get("end"), 0.0);
    lista_mut(&mut proj, "texts")?.push(x);
    save(film, &mut proj)?;
    println!(
        "Dodano {} [{id_out}] {start_out:.2}–{end_out:.2} s: {}",
        if napis { "napis" } else { "tekst" },
        system::repr_napisu(&tekst)
    );
    Ok(0)
}

fn inny_kadr(info: &Dane, canvas: &Dane) -> bool {
    let w = info
        .get("w")
        .filter(|x| x.prawda())
        .and_then(|x| edytor::float_z_dane(x).ok())
        .unwrap_or(0.0);
    let h = info
        .get("h")
        .filter(|x| x.prawda())
        .and_then(|x| edytor::float_z_dane(x).ok())
        .unwrap_or(0.0);
    let cw = edytor::float_or(canvas.get("w"), 0.0);
    let ch = edytor::float_or(canvas.get("h"), 0.0);
    if w == 0.0 || h == 0.0 || ch == 0.0 {
        return false;
    }
    let k = cw / ch;
    (w / h - k).abs() > 0.02 * k
}

fn fit_z_arg(pola: &Map<String, Value>, domyslny: &str) -> String {
    if arg_flaga(pola, "wypelnij") {
        "cover".to_owned()
    } else if arg_flaga(pola, "rozmyte") {
        "blur".to_owned()
    } else if arg_flaga(pola, "dopasuj") {
        "contain".to_owned()
    } else {
        domyslny.to_owned()
    }
}

fn kadr_z_arg(pola: &Map<String, Value>) -> Vec<(&'static str, f64)> {
    let mut out = Vec::new();
    for k in ["fx", "fy", "zoom"] {
        if let Some(v) = arg_f64(pola, k) {
            let (lo, hi): (f64, f64) = if k == "zoom" { (1.0, 3.0) } else { (0.0, 1.0) };
            out.push((k, hi.min(lo.max(v))));
        }
    }
    out
}

fn cmd_dodaj_klip(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let proj = load(film)?;
    let plik = arg_tekst_wymagany(pola, "plik")?;
    let Some(src) = resolve(&plik) else {
        return Err(BladSkryptu::SystemExit(format!("to nie film ani obraz: {plik}")));
    };
    let Some(kind) = edytor::media_kind(&src) else {
        return Err(BladSkryptu::SystemExit(format!("to nie film ani obraz: {plik}")));
    };
    if !matches!(kind, "video" | "image") {
        return Err(BladSkryptu::SystemExit(format!("to nie film ani obraz: {plik}")));
    }
    let info = util::probe_edytor(&src);
    let dur = if kind == "image" {
        3.0
    } else {
        match info.get("duration") {
            Some(v) if v.prawda() => edytor::float_or(Some(v), 3.0),
            _ => 3.0,
        }
    };
    let od = match arg_f64(pola, "od") {
        Some(v) if v != 0.0 => v,
        _ => 0.0,
    };
    let do_ = match arg_f64(pola, "do") {
        Some(v) => v,
        None => {
            if kind == "image" {
                od + dur
            } else {
                dur
            }
        }
    };
    let tempo = arg_f64_lub(pola, "tempo", 1.0);
    let canvas = proj.get("canvas").cloned().unwrap_or_else(Dane::pusty);
    let dom_fit = if inny_kadr(&info, &canvas) { "blur" } else { "contain" };
    let fit = fit_z_arg(pola, dom_fit);
    let mut c = Dane::pusty();
    c.set("id", Dane::Str(new_id("c")));
    c.set("src", Dane::Str(edytor::tekst_sciezki(&src)));
    c.set("kind", Dane::Str(kind.to_owned()));
    c.set("in", Dane::Float(od));
    c.set("out", Dane::Float(do_));
    c.set(
        "speed",
        if kind == "image" {
            Dane::Int(1)
        } else {
            Dane::Float(tempo)
        },
    );
    c.set("volume", Dane::Int(1));
    c.set("muted", Dane::Bool(false));
    c.set("fit", Dane::Str(fit));
    for (k, v) in kadr_z_arg(pola) {
        c.set(k, Dane::Float(v));
    }
    let id_out = edytor::tekst_opcji(c.get("id"));
    let speed_val = edytor::float_or(c.get("speed"), 1.0);
    let mut clips = lista_z(&proj, "clips");
    let pos = match arg_i64(pola, "pozycja") {
        Some(p) => p.clamp(0, clips.len() as i64) as usize,
        None => clips.len(),
    };
    clips.insert(pos, c);
    let mut nowy = proj.clone();
    nowy.set("clips", Dane::List(clips));
    let mut nowy = edytor::remap_times(&proj, &nowy);
    save(film, &mut nowy)?;
    println!(
        "Dodano klip [{id_out}] {} na pozycji {pos} ({:.2} s)",
        edytor::nazwa_sciezki(&src),
        (do_ - od) / speed_val
    );
    Ok(0)
}

fn cmd_kadr(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let id = arg_tekst_wymagany(pola, "id")?;
    let kadr = kadr_z_arg(pola);
    {
        let clips = lista_mut(&mut proj, "clips")?;
        let Some(idx) = clips
            .iter()
            .position(|x| x.get("id").and_then(Dane::as_str) == Some(id.as_str()))
        else {
            return Err(BladSkryptu::SystemExit(format!(
                "nie ma klipu o id {id} (lista: jarvo skrypt projekt pokaz)"
            )));
        };
        let c = &mut clips[idx];
        let dom = match c.get("fit").filter(|v| v.prawda()) {
            Some(v) => v.tekst(),
            None => "contain".to_owned(),
        };
        let fit = fit_z_arg(pola, &dom);
        c.set("fit", Dane::Str(fit.clone()));
        for (k, v) in &kadr {
            c.set(k, Dane::Float(*v));
        }
        if fit != "cover" && !kadr.is_empty() {
            println!("uwaga: fx/fy/zoom działają przy --wypelnij (fit=cover)");
        }
    }
    save(film, &mut proj)?;
    let clips = lista_z(&proj, "clips");
    let c = clips
        .iter()
        .find(|x| x.get("id").and_then(Dane::as_str) == Some(id.as_str()))
        .cloned()
        .unwrap_or_else(Dane::pusty);
    let tekst_lub =
        |klucz: &str, dom: &str| -> String { c.get(klucz).map(Dane::tekst).unwrap_or_else(|| dom.to_owned()) };
    println!(
        "Kadr [{id}]: {} fx={} fy={} zoom={}",
        edytor::tekst_opcji(c.get("fit")),
        tekst_lub("fx", "0.5"),
        tekst_lub("fy", "0.5"),
        tekst_lub("zoom", "1")
    );
    Ok(0)
}

pub(crate) fn timeline_words(proj: &Dane) -> Result<Vec<Vec<Dane>>, BladSkryptu> {
    let mut out = Vec::new();
    let mut cache: HashMap<PathBuf, Option<Dane>> = HashMap::new();
    for (c, s, _e) in edytor::layout_clips(&lista_z(proj, "clips")) {
        let src = sciezka(&edytor::tekst_opcji(c.get("src")));
        if !cache.contains_key(&src) {
            let p = edytor::speech_path(&src);
            let d = if p.is_file() {
                let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?;
                Some(json_dane(&tekst)?)
            } else {
                None
            };
            cache.insert(src.clone(), d);
        }
        let Some(d) = cache.get(&src).and_then(|x| x.as_ref()).filter(|x| x.prawda()) else {
            continue;
        };
        let in_c = edytor::float_or(c.get("in"), 0.0);
        let out_c = edytor::float_or(c.get("out"), 0.0);
        let sp = predkosc_elementu(&c)?;
        for w in lista_z(d, "words") {
            let Some(l) = w.jako_lista() else { continue };
            if l.len() < 3 {
                continue;
            }
            let w0 = edytor::float_or(l.first(), 0.0);
            let w1 = edytor::float_or(l.get(1), 0.0);
            let mid = (w0 + w1) / 2.0;
            if !(in_c <= mid && mid < out_c) {
                continue;
            }
            out.push(vec![
                Dane::Float(s + (w0.max(in_c) - in_c) / sp),
                Dane::Float(s + (w1.min(out_c) - in_c) / sp),
                l.get(2).cloned().unwrap_or(Dane::Null),
            ]);
        }
    }
    Ok(out)
}

fn cmd_napisy(film: &Path, pola: &Map<String, Value>, argv: &[String]) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let texts = lista_z(&proj, "texts");
    let old = texts.iter().find(|x| x.get("cap").is_some_and(Dane::prawda)).cloned();
    let mut look = Dane::pusty();
    if let Some(old_d) = &old {
        for k in ["x", "y", "size", "color", "bg", "style", "font", "bold", "maxw", "hl"] {
            if let Some(v) = old_d.get(k) {
                look.set(k, v.clone());
            }
        }
    }
    if let Some(k) = karaoke_z_arg(pola, argv) {
        look.set("hl", Dane::Str(if k.is_empty() { KARAOKE_HL.to_owned() } else { k }));
    }
    if let Some(kroj) = arg_tekst(pola, "kroj")
        && let Some(font) = kroj_z_nazwy(Some(kroj.as_str()))?
    {
        look.set("font", Dane::Str(font));
    }
    let lines: Vec<Dane> = if let Some(srt) = arg_tekst(pola, "srt").filter(|s| !s.is_empty()) {
        let tekst = czytaj_lossy(&sciezka(&srt))?;
        edytor::parse_srt(&tekst, 5000)
    } else {
        let words = timeline_words(&proj)?;
        if words.is_empty() {
            return Err(BladSkryptu::SystemExit(
                "brak analizy mowy: w edytorze „Mowa → Wykryj mowę”, albo podaj --srt".to_owned(),
            ));
        }
        let words_dane: Vec<Dane> = words.into_iter().map(Dane::List).collect();
        let pionowe = pion(&proj).prawda();
        let canvas = proj.get("canvas").cloned().unwrap_or_else(Dane::pusty);
        let fps = match canvas.get("fps") {
            Some(v) if v.prawda() => edytor::float_or(Some(v), 30.0),
            _ => 30.0,
        };
        let ciecia: Vec<f64> = edytor::layout_clips(&lista_z(&proj, "clips"))
            .into_iter()
            .skip(1)
            .map(|x| x.1)
            .collect();
        let zasady = ZasadyNapisy {
            max_chars: if pionowe {
                edytor::NAPIS_ZNAKI_PION
            } else {
                edytor::NAPIS_ZNAKI
            },
            max_lines: if look.get("hl").is_some_and(Dane::prawda) { 1 } else { 2 },
            fps,
            ciecia,
            ..Default::default()
        };
        edytor::lines_from_words(&words_dane, &zasady)
    };
    let t = total(&proj);
    let mut nowe: Vec<Dane> = texts
        .into_iter()
        .filter(|x| !x.get("cap").is_some_and(Dane::prawda))
        .collect();
    let pion_d = pion(&proj);
    for k in lines {
        let start = edytor::float_or(k.get("start"), 0.0);
        if start >= t {
            continue;
        }
        let end = edytor::float_or(k.get("end"), 0.0).min(t);
        let mut entry = cap_default();
        scal(&mut entry, &pion_d);
        scal(&mut entry, &look);
        entry.set("id", Dane::Str(new_id("t")));
        entry.set("cap", Dane::Bool(true));
        entry.set("start", Dane::Float(start));
        entry.set("end", Dane::Float(end));
        entry.set("text", k.get("text").cloned().unwrap_or(Dane::Str(String::new())));
        if k.get("words").is_some_and(Dane::prawda)
            && let Some(w) = k.get("words")
        {
            entry.set("words", w.clone());
        }
        nowe.push(entry);
    }
    let liczba = nowe.iter().filter(|x| x.get("cap").is_some_and(Dane::prawda)).count();
    proj.set("texts", Dane::List(nowe));
    save(film, &mut proj)?;
    println!("Napisy: {liczba} linii");
    Ok(0)
}

fn cmd_przejscie(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let clips = lista_z(&proj, "clips");
    let wszystkie = arg_flaga(pola, "wszystkie");
    let id_arg = arg_tekst(pola, "id");
    let cele: Vec<usize> = if wszystkie {
        if clips.is_empty() {
            Vec::new()
        } else {
            (0..clips.len() - 1).collect()
        }
    } else {
        let Some(id) = id_arg.filter(|s| !s.is_empty()) else {
            return Err(BladSkryptu::SystemExit(
                "podaj id klipu przed cięciem (z `pokaz`) albo --wszystkie".to_owned(),
            ));
        };
        let Some(i) = clips
            .iter()
            .position(|x| x.get("id").and_then(Dane::as_str) == Some(id.as_str()))
        else {
            return Err(BladSkryptu::SystemExit(format!(
                "nie ma klipu o id {id} (lista: jarvo skrypt projekt pokaz)"
            )));
        };
        if i + 1 == clips.len() {
            return Err(BladSkryptu::SystemExit(
                "za ostatnim klipem nie ma cięcia: przejście ustawiasz na klipie przed cięciem".to_owned(),
            ));
        }
        vec![i]
    };
    if cele.is_empty() {
        return Err(BladSkryptu::SystemExit(
            "jeden klip: nie ma cięcia na przejście".to_owned(),
        ));
    }
    let usun = arg_flaga(pola, "usun");
    let typ_arg = arg_tekst(pola, "typ").filter(|s| !s.is_empty());
    let dlugosc_arg = arg_f64(pola, "dlugosc");
    {
        let clips = lista_mut(&mut proj, "clips")?;
        for &i in &cele {
            let c = &mut clips[i];
            if usun {
                c.usun("transition");
                continue;
            }
            let old = c
                .get("transition")
                .filter(|v| v.prawda())
                .cloned()
                .unwrap_or_else(Dane::pusty);
            let typ = match &typ_arg {
                Some(t) => t.clone(),
                None => match old.get("type").filter(|v| v.prawda()) {
                    Some(v) => v.tekst(),
                    None => "fade".to_owned(),
                },
            };
            let baza_dur = match dlugosc_arg {
                Some(v) => v,
                None => match old.get("dur").filter(|v| v.prawda()) {
                    Some(v) => edytor::float_or(Some(v), edytor::PRZEJSCIE_D),
                    None => edytor::PRZEJSCIE_D,
                },
            };
            let dur = edytor::zaokraglij(3.0f64.min(0.1f64.max(baza_dur)), 3);
            c.set(
                "transition",
                Dane::slownik([("type", Dane::Str(typ)), ("dur", Dane::Float(dur))]),
            );
        }
    }
    save(film, &mut proj)?;
    let clips = lista_z(&proj, "clips");
    let canvas = proj.get("canvas").cloned().unwrap_or_else(Dane::pusty);
    let fps = edytor::int_or(canvas.get("fps"), 30);
    let trs = edytor::przejscia_osi(&clips, fps);
    let lay = edytor::layout_clips(&clips);
    for &i in &cele {
        let c = &clips[i];
        let e = lay.get(i).map_or(0.0, |x| x.2);
        let tr = trs.get(i).and_then(|x| x.as_ref());
        let stan = match tr {
            Some(tr) => format!(
                "{} {:.2} s",
                edytor::tekst_opcji(tr.get("type")),
                edytor::float_or(tr.get("d"), 0.0)
            ),
            None => {
                if usun || !c.get("transition").is_some_and(Dane::prawda) {
                    "zwykłe cięcie".to_owned()
                } else {
                    "klipy za krótkie, zostaje zwykłe cięcie".to_owned()
                }
            }
        };
        println!("Cięcie po [{}] ({e:.2} s): {stan}", edytor::tekst_opcji(c.get("id")));
    }
    Ok(0)
}

fn cmd_tnij(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let id = arg_tekst_wymagany(pola, "id")?;
    let lay = edytor::layout_clips(&lista_z(&proj, "clips"));
    let Some(k) = lay
        .iter()
        .position(|(c, _, _)| c.get("id").and_then(Dane::as_str) == Some(id.as_str()))
    else {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma klipu o id {id} (lista: jarvo skrypt projekt pokaz)"
        )));
    };
    let (c, s, e) = lay[k].clone();
    let punkty: Vec<f64> = match arg_i64(pola, "czesci").filter(|n| *n != 0) {
        Some(n) => {
            if n < 2 || ((e - s) / n as f64) < MIN_CZESC {
                return Err(BladSkryptu::SystemExit(format!(
                    "klip ma {:.2} s: części muszą mieć co najmniej {MIN_CZESC} s",
                    e - s
                )));
            }
            (1..n).map(|j| s + (e - s) * j as f64 / n as f64).collect()
        }
        None => {
            let w = arg_f64(pola, "w");
            match w {
                Some(w) if s + MIN_CZESC <= w && w <= e - MIN_CZESC => vec![w],
                _ => {
                    return Err(BladSkryptu::SystemExit(format!(
                        "--w musi leżeć w klipie z zapasem {MIN_CZESC} s ({s:.2}–{e:.2} s osi)"
                    )));
                }
            }
        }
    };
    let sp = predkosc_elementu(&c)?;
    let in_c = edytor::float_or(c.get("in"), 0.0);
    let out_c = edytor::float_or(c.get("out"), 0.0);
    let mut granice: Vec<Dane> = Vec::with_capacity(punkty.len() + 2);
    granice.push(c.get("in").cloned().unwrap_or(Dane::Float(in_c)));
    for t in &punkty {
        granice.push(Dane::Float(edytor::zaokraglij(in_c + (t - s) * sp, 4)));
    }
    granice.push(c.get("out").cloned().unwrap_or(Dane::Float(out_c)));
    let mut czesci: Vec<Dane> = Vec::new();
    for j in 0..granice.len() - 1 {
        let mut x = c.clone();
        if j == 0 {
            x.set("id", c.get("id").cloned().unwrap_or(Dane::Null));
        } else {
            x.set("id", Dane::Str(new_id("c")));
        }
        x.set("in", granice[j].clone());
        x.set("out", granice[j + 1].clone());
        czesci.push(x);
    }
    let ostatni = czesci.len().saturating_sub(1);
    for x in czesci.iter_mut().take(ostatni) {
        x.usun("transition");
    }
    let lay_czesci = edytor::layout_clips(&czesci);
    let oryginalne = lista_z(&proj, "clips");
    let mut nowe = Vec::new();
    nowe.extend(oryginalne.iter().take(k).cloned());
    nowe.extend(czesci);
    nowe.extend(oryginalne.iter().skip(k + 1).cloned());
    proj.set("clips", Dane::List(nowe));
    save(film, &mut proj)?;
    for (x, xs, xe) in lay_czesci {
        println!(
            "  [{}] {:6.2}–{:6.2}  (źródło {:.2}–{:.2})",
            edytor::tekst_opcji(x.get("id")),
            s + xs,
            s + xe,
            edytor_float(x.get("in")),
            edytor_float(x.get("out"))
        );
    }
    Ok(0)
}

fn edytor_float(v: Option<&Dane>) -> f64 {
    edytor::float_or(v, 0.0)
}

fn wytnij_zakres(proj: &Dane, od: f64, do_: f64) -> Result<Dane, BladSkryptu> {
    let mut clips: Vec<Dane> = Vec::new();
    for (c, s, e) in edytor::layout_clips(&lista_z(proj, "clips")) {
        let kaw: Vec<(f64, f64)> = if do_ <= s || od >= e {
            vec![(s, e)]
        } else {
            vec![(s, od.min(e)), (do_.max(s), e)]
        };
        let kaw: Vec<(f64, f64)> = kaw.into_iter().filter(|(x, y)| *y - *x >= 0.04).collect();
        let sp = predkosc_elementu(&c)?;
        let in_c = edytor::float_or(c.get("in"), 0.0);
        let out_c = edytor::float_or(c.get("out"), 0.0);
        for (j, (x, y)) in kaw.iter().enumerate() {
            let mut n = c.clone();
            if j == 0 {
                n.set("id", c.get("id").cloned().unwrap_or(Dane::Null));
            } else {
                n.set("id", Dane::Str(new_id("c")));
            }
            if *x > s {
                n.set("in", Dane::Float(edytor::zaokraglij(in_c + (*x - s) * sp, 4)));
            } else {
                n.set("in", c.get("in").cloned().unwrap_or(Dane::Float(in_c)));
            }
            if *y < e {
                n.set("out", Dane::Float(edytor::zaokraglij(in_c + (*y - s) * sp, 4)));
            } else {
                n.set("out", c.get("out").cloned().unwrap_or(Dane::Float(out_c)));
            }
            if j + 1 < kaw.len() {
                n.usun("transition");
            }
            clips.push(n);
        }
    }
    if clips.is_empty() {
        return Err(BladSkryptu::SystemExit(
            "po wycięciu nie zostałby żaden klip".to_owned(),
        ));
    }
    let mut nowy = proj.clone();
    nowy.set("clips", Dane::List(clips));
    Ok(edytor::remap_times(proj, &nowy))
}

fn cmd_wytnij(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let proj = load(film)?;
    let t0 = total(&proj);
    let od = arg_f64(pola, "od").ok_or_else(|| traceback("KeyError", "'od'"))?;
    let do_arg = arg_f64(pola, "do").ok_or_else(|| traceback("KeyError", "'do'"))?;
    let od = 0.0f64.max(od);
    let do_ = t0.min(do_arg);
    if do_ - od < 0.02 {
        return Err(BladSkryptu::SystemExit(format!(
            "pusty zakres: film ma {t0:.2} s, --od musi być mniejsze niż --do"
        )));
    }
    let mut nowy = wytnij_zakres(&proj, od, do_)?;
    save(film, &mut nowy)?;
    println!(
        "Wycięto {od:.2}–{do_:.2} s osi; film ma teraz {:.2} s (było {t0:.2} s). Napisy i audio dosunięte.",
        total(&nowy)
    );
    Ok(0)
}

// ------------------------------------------------------------------ audio: biblioteka, wyodrębnienie, lektor

fn cmd_dzwieki(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let kat = edytor::dzwieki_katalog(dzwieki_dir().as_deref());
    let dzwieki = lista_z(&kat, "dzwieki");
    if dzwieki.is_empty() {
        return Err(BladSkryptu::SystemExit(
            "brak biblioteki dźwięków (hq/web/dzwieki, scripts/dzwieki w profilu)".to_owned(),
        ));
    }
    let mut nazwy: IndexMap<String, String> = IndexMap::new();
    for k in lista_z(&kat, "kategorie") {
        let id = edytor::tekst_opcji(k.get("id"));
        let nazwa = edytor::tekst_opcji(k.get("nazwa"));
        nazwy.insert(id, nazwa);
    }
    let kategoria = arg_tekst(pola, "kategoria").filter(|s| !s.is_empty());
    let szukaj = arg_tekst(pola, "szukaj").filter(|s| !s.is_empty());
    let muzyka = arg_flaga(pola, "muzyka");
    let rola = arg_tekst(pola, "rola").filter(|s| !s.is_empty());
    let q = szukaj.unwrap_or_default().to_lowercase();
    let rows: Vec<&Dane> = dzwieki
        .iter()
        .filter(|d| {
            let kat_d = d.get("kat").and_then(Dane::as_str).unwrap_or("");
            let ok_kat = kategoria.as_deref().is_none_or(|k| kat_d == k);
            let ok_muz = !muzyka || kat_d == "muzyka";
            let ok_rola = rola.as_deref().is_none_or(|r| {
                d.get("rola")
                    .and_then(Dane::as_lista)
                    .is_some_and(|l| l.iter().any(|x| x.as_str() == Some(r)))
            });
            let ok_q = if q.is_empty() {
                true
            } else {
                format!(
                    "{} {} {}",
                    edytor::tekst_opcji(d.get("id")),
                    edytor::tekst_opcji(d.get("nazwa")),
                    edytor::tekst_opcji(d.get("en"))
                )
                .to_lowercase()
                .contains(q.as_str())
            };
            ok_kat && ok_muz && ok_rola && ok_q
        })
        .collect();
    if rows.is_empty() {
        let mut role: Vec<String> = Vec::new();
        for d in &dzwieki {
            if let Some(l) = d.get("rola").and_then(Dane::as_lista) {
                for x in l {
                    if let Some(s) = x.as_str()
                        && !role.iter().any(|r| r.as_str() == s)
                    {
                        role.push(s.to_owned());
                    }
                }
            }
        }
        role.sort();
        let mut linia = format!(
            "Nic nie pasuje. Kategorie: {}",
            nazwy.keys().cloned().collect::<Vec<_>>().join(", ")
        );
        if !role.is_empty() {
            linia.push_str(&format!("; role: {}", role.join(", ")));
        }
        println!("{linia}");
        return Ok(1);
    }
    for d in &rows {
        let mut cechy: Vec<String> = Vec::new();
        if let Some(sz) = d.get("szczyt").filter(|v| !matches!(v, Dane::Null)) {
            cechy.push(format!("szczyt {:.2} s", edytor::float_or(Some(sz), 0.0)));
        }
        if let Some(l) = d.get("rola").and_then(Dane::as_lista) {
            for x in l {
                if let Some(s) = x.as_str() {
                    cechy.push(s.to_owned());
                }
            }
        }
        if d.get("gra").is_some_and(Dane::prawda) {
            cechy.push("gra: nie do reklamy".to_owned());
        }
        let kat_id = edytor::tekst_opcji(d.get("kat"));
        let kat_nazwa = nazwy.get(&kat_id).cloned().unwrap_or(kat_id.clone());
        let suffix = if cechy.is_empty() {
            String::new()
        } else {
            format!("  ({})", cechy.join(", "))
        };
        println!(
            "  {:<26} {:<12} {:6.2} s  {}{suffix}",
            edytor::tekst_opcji(d.get("id")),
            kat_nazwa,
            edytor::float_or(d.get("dl"), 0.0),
            edytor::tekst_opcji(d.get("nazwa"))
        );
    }
    let dzwieki_txt = dzwieki_dir()
        .map(|p| edytor::tekst_sciezki(&p))
        .unwrap_or_else(|| "None".to_owned());
    println!(
        "{} z {} (CC0, autorzy w {dzwieki_txt}/LICENCJE.md). Dodaj: jarvo skrypt projekt dodaj-dzwiek <film> <id> --start S (albo --na T: szczyt efektu w T)",
        rows.len(),
        dzwieki.len()
    );
    Ok(0)
}

fn dodaj_plik_audio(
    proj: &mut Dane,
    src: &Path,
    start: f64,
    glosnosc: f64,
    zanik: &ZanikArg,
    od: f64,
    do_: Option<f64>,
) -> Result<(usize, Dane), BladSkryptu> {
    let info = util::probe_edytor(src);
    let dur = match info.get("duration") {
        Some(v) if v.prawda() => edytor::float_z_dane(v)?,
        _ => 0.0,
    };
    let do_val = do_.unwrap_or(dur);
    let prog = if dur > 0.05 { 0.05 } else { 0.0 };
    if do_val - od <= prog {
        return Err(BladSkryptu::SystemExit(format!(
            "pusty dźwięk: {}",
            edytor::tekst_sciezki(src)
        )));
    }
    let mut item = Dane::pusty();
    item.set("id", Dane::Str(new_id("a")));
    item.set("src", Dane::Str(edytor::tekst_sciezki(src)));
    item.set("start", Dane::Float(0.0f64.max(start)));
    item.set("in", Dane::Float(od));
    item.set("out", Dane::Float(do_val));
    item.set("volume", Dane::Float(0.0f64.max(2.0f64.min(glosnosc))));
    for (k, v) in zanik_z_arg(zanik, do_val - od, None)? {
        item.set(k, Dane::Float(v));
    }
    let lista = lista_mut(proj, "audio")?;
    let idx = lista.len();
    lista.push(item.clone());
    Ok((idx, item))
}

fn cmd_dodaj_dzwiek(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let id = arg_tekst_wymagany(pola, "id")?;
    let Some((wpis, _plik)) = edytor::dzwiek_plik(dzwieki_dir().as_deref(), &id) else {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma „{id}” w bibliotece (lista: jarvo skrypt projekt dzwieki)"
        )));
    };
    let dest = edytor::dzwiek_do_filmu(dzwieki_dir().as_deref(), &id, film)?;
    let vol = match arg_f64(pola, "glosnosc") {
        Some(v) => v,
        None => {
            if wpis.get("kat").and_then(Dane::as_str) == Some("muzyka") {
                0.3
            } else {
                1.0
            }
        }
    };
    let szczyt = match wpis.get("szczyt") {
        Some(v) if v.prawda() => edytor::float_or(Some(v), 0.0),
        _ => 0.0,
    };
    let na = arg_f64(pola, "na");
    let start = match na {
        Some(t) => t - szczyt,
        None => arg_f64_lub(pola, "start", 0.0),
    };
    let zanik = zanik_arg_z_pola(pola);
    let (_, item) = dodaj_plik_audio(
        &mut proj,
        &dest,
        0.0f64.max(start),
        vol,
        &zanik,
        0.0f64.max(-start),
        None,
    )?;
    save(film, &mut proj)?;
    let id_item = edytor::tekst_opcji(item.get("id"));
    let start_out = edytor::float_or(item.get("start"), 0.0);
    let dl = edytor::float_or(item.get("out"), 0.0) - edytor::float_or(item.get("in"), 0.0);
    let dopisek = match na {
        Some(t) => format!(", szczyt na {t:.2} s"),
        None => String::new(),
    };
    println!(
        "Dodano dźwięk [{id_item}] {} ({}) od {start_out:.2} s ({dl:.2} s){dopisek}",
        edytor::tekst_opcji(wpis.get("nazwa")),
        edytor::nazwa_sciezki(&dest)
    );
    Ok(0)
}

fn efekt_cel(film: &Path, rodzaj: &str, dl: Option<f64>, ziarno: i64) -> PathBuf {
    let ms = edytor::zaokraglij_do_int(dl.unwrap_or(0.0) * 1000.0);
    zlacz(
        &edytor::rodzic_sciezki(film).join(edytor::DZWIEKI_DIR),
        &format!("efekt-{rodzaj}-{ms}-{ziarno}.wav"),
    )
}

struct EfektKodem {
    plik: PathBuf,
    szczyt: f64,
    dl: f64,
}

impl EfektKodem {
    fn jako_dane(&self) -> Dane {
        Dane::slownik([
            ("plik", Dane::Str(edytor::tekst_sciezki(&self.plik))),
            ("szczyt", Dane::Float(self.szczyt)),
            ("dl", Dane::Float(self.dl)),
        ])
    }
}

fn efekt_kodem(film: &Path, rodzaj: &str, dl_arg: Option<f64>, ziarno: i64) -> Result<EfektKodem, BladSkryptu> {
    let Some((_, id_, dl_dom, srodek)) = EFEKTY_KODEM.iter().copied().find(|(n, _, _, _)| *n == rodzaj) else {
        let nazwy: Vec<&str> = EFEKTY_KODEM.iter().map(|(n, _, _, _)| *n).collect();
        return Err(BladSkryptu::SystemExit(format!(
            "nieznany efekt {}: {}",
            system::repr_napisu(rodzaj),
            nazwy.join(", ")
        )));
    };
    let dl: Option<f64> = match dl_arg {
        None => dl_dom,
        Some(v) => Some(edytor::zaokraglij(EFEKT_DL.0.max(EFEKT_DL.1.min(v)), 3)),
    };
    let py = narzedzia::venv_python(narzedzia::EARSHOT_VENV.as_path());
    let sfx = zlacz_wiele_earshot();
    if !py.exists() || !sfx.is_file() {
        return Err(BladSkryptu::SystemExit(EARSHOT_BRAK.to_owned()));
    }
    let cel = efekt_cel(film, rodzaj, dl, ziarno);
    if let Some(parent) = cel.parent() {
        fs::create_dir_all(parent).map_err(|e| BladSkryptu::from(Blad::systemu(e, parent)))?;
    }
    let tmp = edytor::z_nazwa(&cel, &format!(".{}.part.wav", edytor::rdzen_sciezki(&cel)));
    let mut opcje = Map::new();
    if let Some(d) = dl.filter(|d| *d != 0.0) {
        opcje.insert("dur".to_owned(), json!(d));
        if srodek {
            opcje.insert("apex".to_owned(), json!(edytor::zaokraglij(d / 2.0, 3)));
        }
    }
    let zad = json!({
        "id": id_,
        "plik": edytor::tekst_sciezki(&tmp),
        "ziarno": ziarno,
        "opcje": Value::Object(opcje),
    });
    let zad_tekst = serde_json::to_string(&zad).unwrap_or_default();
    let wynik = (|| -> Result<EfektKodem, BladSkryptu> {
        let mut cmd = Command::new(py.as_path());
        cmd.arg("-c")
            .arg(EARSHOT_ZADANIE)
            .arg(&zad_tekst)
            .env("PYTHONPATH", edytor::tekst_sciezki(narzedzia::EARSHOT.as_path()))
            .env("NUMBA_NUM_THREADS", "2")
            .env("OPENBLAS_NUM_THREADS", "2")
            .env("OMP_NUM_THREADS", "2");
        let program = edytor::tekst_sciezki(&py);
        let r = uruchom_z_limitem(cmd, &program, Duration::from_secs(600))?;
        if proces::kod(r.status) != 0 || !tmp.is_file() {
            let stderr = String::from_utf8_lossy(&r.stderr);
            let linia_bledu = ostatnia_linia_lub(&stderr, "efekt się nie wygenerował");
            return Err(BladSkryptu::SystemExit(format!(
                "earshot: {}",
                linia_bledu.chars().take(300).collect::<String>()
            )));
        }
        przenosne::zamien(&tmp, &cel).map_err(|e| BladSkryptu::from(Blad::systemu2(e, &tmp, &cel)))?;
        let stdout = String::from_utf8_lossy(&r.stdout);
        let linia = stdout
            .trim()
            .lines()
            .last()
            .ok_or_else(|| traceback("IndexError", "list index out of range"))?
            .to_owned();
        let v = parsuj_json(&linia)?;
        let szczyt = v.get("szczyt").map(wartosc_f64).transpose()?.unwrap_or(0.0);
        let dl_wynik = v.get("dl").map(wartosc_f64).transpose()?.unwrap_or(0.0);
        Ok(EfektKodem {
            plik: cel.clone(),
            szczyt: edytor::zaokraglij(szczyt, 3),
            dl: edytor::zaokraglij(dl_wynik, 3),
        })
    })();
    let _ = fs::remove_file(&tmp);
    wynik
}

fn zlacz_wiele_earshot() -> PathBuf {
    zlacz(narzedzia::EARSHOT.as_path(), "earshot/forge/sfx.py")
}

fn cmd_efekt(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let rodzaj = arg_tekst_wymagany(pola, "rodzaj")?;
    let dlugosc = arg_f64(pola, "dlugosc");
    let ziarno = arg_i64(pola, "ziarno").unwrap_or(1);
    let e = efekt_kodem(film, &rodzaj, dlugosc, ziarno)?;
    if arg_flaga(pola, "tylko_plik") {
        if arg_flaga(pola, "json") {
            println!("{}", edytor::json_dumps(&e.jako_dane(), None, false));
        } else {
            println!(
                "Efekt {rodzaj}: {} ({:.2} s, szczyt {:.2} s)",
                edytor::tekst_sciezki(&e.plik),
                e.dl,
                e.szczyt
            );
        }
        return Ok(0);
    }
    let mut proj = load(film)?;
    let na = arg_f64(pola, "na");
    let start = match na {
        Some(t) => t - e.szczyt,
        None => arg_f64_lub(pola, "start", 0.0),
    };
    let glosnosc = arg_f64_lub(pola, "glosnosc", 1.0);
    let zanik = zanik_arg_z_pola(pola);
    let (idx, item) = dodaj_plik_audio(
        &mut proj,
        &e.plik,
        0.0f64.max(start),
        glosnosc,
        &zanik,
        0.0f64.max(-start),
        None,
    )?;
    if let Some(Dane::List(audio)) = proj.get_mut("audio")
        && let Some(x) = audio.get_mut(idx)
    {
        x.set("rola", Dane::Str("efekt".to_owned()));
    }
    save(film, &mut proj)?;
    let id_item = edytor::tekst_opcji(item.get("id"));
    let start_out = edytor::float_or(item.get("start"), 0.0);
    let dopisek = match na {
        Some(t) => format!(", szczyt na {t:.2} s"),
        None => String::new(),
    };
    println!(
        "Dodano efekt [{id_item}] {rodzaj} ({}, {:.2} s) od {start_out:.2} s{dopisek}",
        edytor::nazwa_sciezki(&e.plik),
        e.dl
    );
    if arg_flaga(pola, "json") {
        let mut wynik = e.jako_dane();
        wynik.set("id", Dane::Str(id_item));
        wynik.set("start", Dane::Float(start_out));
        println!("{}", edytor::json_dumps(&wynik, None, false));
    }
    Ok(0)
}

fn efekt(id_: &str) -> Result<Dane, BladSkryptu> {
    let Some((wpis, _)) = edytor::dzwiek_plik(dzwieki_dir().as_deref(), id_) else {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma „{id_}” w bibliotece (lista: jarvo skrypt projekt dzwieki)"
        )));
    };
    if wpis.get("kat").and_then(Dane::as_str) == Some("muzyka") {
        return Err(BladSkryptu::SystemExit(format!("„{id_}” to podkład, nie efekt")));
    }
    Ok(wpis)
}

fn rola_ids(rola: &str) -> Vec<String> {
    let kat = edytor::dzwieki_katalog(dzwieki_dir().as_deref());
    kat.get("role")
        .and_then(|r| r.get(rola))
        .and_then(Dane::as_lista)
        .map(|l| l.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

fn miejsce_na_audio(proj: &Dane, ile: usize) -> Result<(), BladSkryptu> {
    let jest = lista_z(proj, "audio").len();
    if jest + ile > edytor::MAX_AUDIO {
        return Err(BladSkryptu::SystemExit(format!(
            "za dużo audio: projekt ma {jest}, doszłoby {ile}, a edytor bierze najwyżej {} (połącz efekty w jeden plik albo usuń zbędne: jarvo skrypt projekt usun)",
            edytor::MAX_AUDIO
        )));
    }
    Ok(())
}

fn poloz_efekt(
    film: &Path,
    proj: &mut Dane,
    id_: &str,
    szczyt_na: f64,
    glosnosc: f64,
    rozbieg: Option<f64>,
) -> Result<(usize, Dane), BladSkryptu> {
    let wpis = efekt(id_)?;
    let sz = match wpis.get("szczyt") {
        Some(v) if v.prawda() => edytor_float_opt(Some(v)),
        _ => 0.0,
    };
    let od = match rozbieg {
        Some(r) if sz > r => sz - r,
        _ => 0.0,
    };
    let mut start = szczyt_na - (sz - od);
    let mut od = od;
    if start < 0.0 {
        od -= start;
        start = 0.0;
    }
    let zanik = ZanikArg {
        narastanie: if od > 0.0 { Some(0.3f64.min(sz - od)) } else { None },
        wyciszanie: None,
    };
    let dest = edytor::dzwiek_do_filmu(dzwieki_dir().as_deref(), id_, film)?;
    dodaj_plik_audio(proj, &dest, start, glosnosc, &zanik, od, None)
}

fn edytor_float_opt(v: Option<&Dane>) -> f64 {
    edytor::float_or(v, 0.0)
}

fn zdania_w_projekcie(proj: &Dane) -> usize {
    let ids = rola_ids("uderzenie");
    lista_z(proj, "audio")
        .iter()
        .filter(|m| {
            let src = match m.get("src") {
                Some(v) if v.prawda() => v.tekst(),
                _ => String::new(),
            };
            let stem = edytor::rdzen_sciezki(&sciezka(&src));
            let vol = match m.get("volume") {
                Some(v) if v.prawda() => edytor::float_or(Some(v), 0.0),
                _ => 0.0,
            };
            ids.contains(&stem) && vol >= 0.8
        })
        .count()
}

fn cmd_zdanie(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let na = arg_f64(pola, "na").ok_or_else(|| traceback("KeyError", "'na'"))?;
    let przed = arg_tekst(pola, "przed");
    let uderzenie = arg_tekst(pola, "uderzenie");
    let po = arg_tekst(pola, "po");
    let mut czesci: Vec<(String, Option<String>)> = Vec::new();
    for (r, v) in [("narastanie", przed), ("uderzenie", uderzenie), ("blysk", po)] {
        if v.as_deref() != Some("brak") {
            czesci.push((r.to_owned(), v));
        }
    }
    let mut wybrane: Vec<(String, String)> = Vec::new();
    for (r, v) in czesci {
        let id_ = match v {
            Some(s) if !s.is_empty() => s,
            _ => rola_ids(&r)
                .into_iter()
                .next()
                .ok_or_else(|| traceback("IndexError", "list index out of range"))?,
        };
        wybrane.push((r, id_));
    }
    miejsce_na_audio(&proj, wybrane.len())?;
    let byly = zdania_w_projekcie(&proj);
    println!("Zdanie dźwiękowe na {na:.2} s:");
    let odstep = arg_f64_lub(pola, "odstep", ZDANIE_ODSTEP);
    let rozbieg = arg_f64_lub(pola, "rozbieg", ZDANIE_ROZBIEG);
    let glosnosc_arg = arg_f64_lub(pola, "glosnosc", 1.0);
    let mut ma_uderzenie = false;
    for (rola, id_) in &wybrane {
        let na_roli = na + if rola == "blysk" { odstep } else { 0.0 };
        let mnoznik = match rola.as_str() {
            "narastanie" => 0.5,
            "uderzenie" => 0.9,
            "blysk" => 0.45,
            _ => 1.0,
        };
        let glosnosc = edytor::zaokraglij(mnoznik * glosnosc_arg, 3);
        let rozbieg_roli = if rola == "narastanie" { Some(rozbieg) } else { None };
        let (_, item) = poloz_efekt(film, &mut proj, id_, na_roli, glosnosc, rozbieg_roli)?;
        if rola == "uderzenie" {
            ma_uderzenie = true;
        }
        println!(
            "  {:<10} [{}] {:<20} od {:6.2} s, szczyt {na_roli:6.2} s, głośność {:.2}",
            rola,
            edytor::tekst_opcji(item.get("id")),
            id_,
            edytor::float_or(item.get("start"), 0.0),
            edytor::float_or(item.get("volume"), 0.0)
        );
    }
    save(film, &mut proj)?;
    if byly as i64 + i64::from(ma_uderzenie) > ZDANIE_MAX {
        println!(
            "⚠ to już {}. głośne uderzenie w filmie: częste traci siłę (najwyżej {ZDANIE_MAX}: finał i jedna kulminacja; resztę zrób mniejszym efektem albo ciszą przed akcentem)",
            byly + 1
        );
    }
    Ok(0)
}

struct ElementSerii {
    id: String,
    t: f64,
    glosnosc: f64,
    pominiete: usize,
    zamiast: Option<usize>,
    od: Option<f64>,
    do_: Option<f64>,
}

fn plan_serii(
    czasy_arg: &[f64],
    ids: &[String],
    ruchy: &IndexMap<String, f64>,
    od: f64,
    do_: f64,
    odstep: f64,
) -> Result<Vec<ElementSerii>, BladSkryptu> {
    let mut czasy = czasy_arg.to_vec();
    czasy.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = czasy.len();
    let vol: Vec<f64> = (0..n)
        .map(|i| {
            if n > 1 {
                edytor::zaokraglij(od + (do_ - od) * i as f64 / (n - 1) as f64, 3)
            } else {
                od
            }
        })
        .collect();
    let mut grupy: Vec<Vec<usize>> = Vec::new();
    for (i, t) in czasy.iter().enumerate() {
        if let Some(last) = grupy.last_mut()
            && let Some(prev) = last.last().copied()
            && *t - czasy[prev] < odstep
        {
            last.push(i);
            continue;
        }
        grupy.push(vec![i]);
    }
    let mut out = Vec::new();
    let mut k = 0usize;
    for g in grupy {
        if g.len() <= 2 {
            let id_ = if ids.is_empty() {
                return Err(traceback("ZeroDivisionError", "integer modulo by zero"));
            } else {
                ids[k % ids.len()].clone()
            };
            out.push(ElementSerii {
                id: id_,
                t: czasy[g[0]],
                glosnosc: vol[g[0]],
                pominiete: g.len() - 1,
                zamiast: None,
                od: None,
                do_: None,
            });
            k += 1;
            continue;
        }
        let a = czasy[g[0]];
        let b = czasy[*g.last().unwrap_or(&g[0])];
        let mut best: Option<(String, f64)> = None;
        for (nazwa, dl) in ruchy {
            let d = (*dl - (b - a + 0.2)).abs();
            if best.as_ref().is_none_or(|(_, bd)| d < *bd) {
                best = Some((nazwa.clone(), d));
            }
        }
        let Some((w, _)) = best else {
            return Err(traceback("ValueError", "min() arg is an empty sequence"));
        };
        let suma: f64 = g.iter().map(|i| vol[*i]).sum();
        out.push(ElementSerii {
            id: w,
            t: edytor::zaokraglij((a + b) / 2.0, 3),
            glosnosc: edytor::zaokraglij(suma / g.len() as f64, 3),
            pominiete: 0,
            zamiast: Some(g.len()),
            od: Some(a),
            do_: Some(b),
        });
    }
    Ok(out)
}

fn cmd_seria(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let czasy_spec = arg_tekst_wymagany(pola, "czasy")?;
    let mut czasy: Vec<f64> = Vec::new();
    for x in czasy_spec.replace(';', ",").split(',') {
        if x.trim().is_empty() {
            continue;
        }
        match x.trim().parse::<f64>() {
            Ok(v) => czasy.push(v),
            Err(_) => {
                return Err(BladSkryptu::SystemExit(
                    "--czasy: liczby sekund po przecinku, np. 2.0,2.2,2.4".to_owned(),
                ));
            }
        }
    }
    if czasy.len() < 2 {
        return Err(BladSkryptu::SystemExit(
            "seria to co najmniej 2 czasy (jeden efekt: dodaj-dzwiek --na T)".to_owned(),
        ));
    }
    let pierwszy = match arg_tekst(pola, "id").filter(|s| !s.is_empty()) {
        Some(id) => id,
        None => rola_ids("pojawienie")
            .into_iter()
            .next()
            .ok_or_else(|| traceback("IndexError", "list index out of range"))?,
    };
    let w = efekt(&pierwszy)?;
    let mut drugi = arg_tekst(pola, "id2").filter(|s| !s.is_empty());
    if drugi.is_none() {
        let rola_pierwsza = w
            .get("rola")
            .and_then(Dane::as_lista)
            .and_then(|l| l.first())
            .map(Dane::tekst)
            .unwrap_or_else(|| "?".to_owned());
        let mut para = Vec::new();
        for i in rola_ids(&rola_pierwsza) {
            if i == pierwszy {
                continue;
            }
            let e_i = efekt(&i)?;
            if !opcje_rowne(e_i.get("sha256"), w.get("sha256")) {
                para.push(i);
            }
        }
        drugi = para.into_iter().next();
    }
    match &drugi {
        Some(d) => {
            let _ = efekt(d)?;
        }
        None => println!(
            "⚠ „{pierwszy}” nie ma pary w swojej roli: jeden plik raz za razem brzmi jak karabin (podaj --id2)"
        ),
    }
    let mut ruchy: IndexMap<String, f64> = IndexMap::new();
    for i in rola_ids("ruch") {
        let e = efekt(&i)?;
        let dl = match e.get("dl") {
            Some(v) if v.prawda() => edytor_float_opt(Some(v)),
            _ => 0.0,
        };
        ruchy.insert(i, dl);
    }
    let ids: Vec<String> = std::iter::once(pierwszy.clone()).chain(drugi.iter().cloned()).collect();
    let plan = plan_serii(
        &czasy,
        &ids,
        &ruchy,
        arg_f64_lub(pola, "glosnosc_od", SERIA_GLOSNOSC.0),
        arg_f64_lub(pola, "glosnosc_do", SERIA_GLOSNOSC.1),
        SERIA_ODSTEP,
    )?;
    miejsce_na_audio(&proj, plan.len())?;
    for x in &plan {
        let (_, item) = poloz_efekt(film, &mut proj, &x.id, x.t, x.glosnosc, None)?;
        let id_item = edytor::tekst_opcji(item.get("id"));
        let volume = edytor::float_or(item.get("volume"), 0.0);
        if let Some(zamiast) = x.zamiast {
            println!(
                "  {:6.2}–{:.2} s: {zamiast} trafień gęściej niż co {} s → jeden {} [{id_item}] (szczyt {:.2} s, głośność {volume:.2})",
                x.od.unwrap_or(0.0),
                x.do_.unwrap_or(0.0),
                py_g(SERIA_ODSTEP),
                x.id,
                x.t
            );
        } else {
            let dopisek = if x.pominiete != 0 {
                format!("  (pominięte {} za blisko)", x.pominiete)
            } else {
                String::new()
            };
            println!(
                "  {:6.2} s  {:<12} [{id_item}] głośność {volume:.2}{dopisek}",
                x.t, x.id
            );
        }
    }
    save(film, &mut proj)?;
    Ok(0)
}

// ------------------------------------------------------------------ słyszalność efektów

fn obwiednia_db(x: &[f64], sr: i64) -> Vec<f64> {
    let n = (sr / 100).max(1) as usize;
    let mut out = Vec::new();
    if x.len() < n {
        return out;
    }
    let mut i = 0usize;
    while i + n <= x.len() {
        let e = x[i..i + n].iter().map(|v| v * v).sum::<f64>() / n as f64;
        out.push(if e > 1e-10 { 10.0 * e.log10() } else { -100.0 });
        i += n;
    }
    out
}

fn pcm_mono(path: &Path, od: f64, dl: Option<f64>, sr: i64) -> Result<Vec<f64>, BladSkryptu> {
    let mut cmd: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-ss".to_owned(),
        format!("{:.3}", 0.0f64.max(od)),
    ];
    if let Some(d) = dl.filter(|d| *d != 0.0) {
        cmd.push("-t".to_owned());
        cmd.push(format!("{d:.3}"));
    }
    cmd.extend([
        "-i".to_owned(),
        edytor::tekst_sciezki(path),
        "-vn".to_owned(),
        "-ac".to_owned(),
        "1".to_owned(),
        "-ar".to_owned(),
        sr.to_string(),
        "-f".to_owned(),
        "f32le".to_owned(),
        "-".to_owned(),
    ]);
    let r = uruchom_capture(&cmd)?;
    if proces::kod(r.status) != 0 {
        return Err(blad_wywolania(&cmd, proces::kod(r.status)));
    }
    let bajty = &r.stdout[..r.stdout.len() / 4 * 4];
    let mut out = Vec::with_capacity(bajty.len() / 4);
    for c in bajty.as_chunks::<4>().0 {
        let b = [c[0], c[1], c[2], c[3]];
        let f = if cfg!(target_endian = "big") {
            f32::from_be_bytes(b)
        } else {
            f32::from_le_bytes(b)
        };
        out.push(f as f64);
    }
    Ok(out)
}

fn srednia_db(v: &[f64]) -> f64 {
    let e = if v.is_empty() {
        0.0
    } else {
        v.iter().map(|x| 10f64.powf(x / 10.0)).sum::<f64>() / v.len() as f64
    };
    if e > 1e-10 { 10.0 * e.log10() } else { -100.0 }
}

fn przerwy_w_tle(tlo: &[f64]) -> (f64, Vec<(f64, f64)>) {
    let mut zywe: Vec<f64> = tlo.iter().copied().filter(|v| *v > -60.0).collect();
    zywe.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let prog = if zywe.is_empty() {
        SLUCH_OBECNY
    } else {
        let idx = (0.9 * (zywe.len() as f64 - 1.0)) as usize;
        SLUCH_OBECNY.max(zywe[idx.min(zywe.len() - 1)] - 20.0)
    };
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < tlo.len() {
        if tlo[i] < prog {
            let mut j = i;
            while j < tlo.len() && tlo[j] < prog {
                j += 1;
            }
            if (j - i) as f64 / 100.0 >= SLUCH_PRZERWA {
                out.push((i as f64 / 100.0, j as f64 / 100.0));
            }
            i = j;
        } else {
            i += 1;
        }
    }
    (prog, out)
}

#[derive(Clone, Debug)]
pub(crate) struct Zdarzenie {
    pub(crate) id: Option<String>,
    pub(crate) nazwa: Option<String>,
    pub(crate) start: f64,
    pub(crate) env: Vec<f64>,
    pub(crate) glosnosc: Option<f64>,
    pub(crate) rola: Vec<String>,
    pub(crate) src: Option<String>,
}

#[derive(Clone, Debug)]
struct WierszOceny {
    id: Option<String>,
    nazwa: Option<String>,
    t: f64,
    szczyt_db: f64,
    efekt_db: f64,
    tlo_db: f64,
    zapas_db: f64,
    ocena: String,
    porada: Option<String>,
    rola: Vec<String>,
}

#[derive(Clone, Debug)]
struct Raport {
    efekty: Vec<WierszOceny>,
    czysto: usize,
    slychac: usize,
    zagluszony: usize,
    brak: usize,
    wymagane_czysto: usize,
    prog_przerwy_db: f64,
    przerwy: Vec<(f64, f64)>,
    dlugosc: f64,
    ok: bool,
    bledy: Vec<String>,
}

impl Raport {
    fn jako_dane(&self) -> Dane {
        let mut efekty = Vec::new();
        for w in &self.efekty {
            let mut m = Dane::pusty();
            m.set("id", w.id.as_ref().map(|s| Dane::Str(s.clone())).unwrap_or(Dane::Null));
            m.set(
                "nazwa",
                w.nazwa.as_ref().map(|s| Dane::Str(s.clone())).unwrap_or(Dane::Null),
            );
            m.set("t", Dane::Float(w.t));
            m.set("szczyt_db", Dane::Float(w.szczyt_db));
            m.set("efekt_db", Dane::Float(w.efekt_db));
            m.set("tlo_db", Dane::Float(w.tlo_db));
            m.set("zapas_db", Dane::Float(w.zapas_db));
            m.set("ocena", Dane::Str(w.ocena.clone()));
            m.set(
                "porada",
                w.porada.as_ref().map(|s| Dane::Str(s.clone())).unwrap_or(Dane::Null),
            );
            m.set(
                "rola",
                Dane::List(w.rola.iter().map(|s| Dane::Str(s.clone())).collect()),
            );
            efekty.push(m);
        }
        let mut ile = Dane::pusty();
        ile.set("czysto", Dane::Int(self.czysto as i64));
        ile.set("slychac", Dane::Int(self.slychac as i64));
        ile.set("zagluszony", Dane::Int(self.zagluszony as i64));
        ile.set("brak", Dane::Int(self.brak as i64));
        let przerwy: Vec<Dane> = self
            .przerwy
            .iter()
            .map(|(a, b)| Dane::List(vec![Dane::Float(*a), Dane::Float(*b)]))
            .collect();
        Dane::slownik([
            ("efekty", Dane::List(efekty)),
            ("ile", ile),
            ("wymagane_czysto", Dane::Int(self.wymagane_czysto as i64)),
            ("prog_przerwy_db", Dane::Float(self.prog_przerwy_db)),
            ("przerwy", Dane::List(przerwy)),
            ("dlugosc", Dane::Float(self.dlugosc)),
            ("ok", Dane::Bool(self.ok)),
            (
                "bledy",
                Dane::List(self.bledy.iter().map(|s| Dane::Str(s.clone())).collect()),
            ),
        ])
    }
}

pub(crate) fn ocena_slyszalnosci_json(zdarzenia: &[Zdarzenie], tlo: &[f64], dur: f64) -> Value {
    edytor::json_z_dane(&ocena_slyszalnosci(zdarzenia, tlo, dur).jako_dane())
}

fn ocena_slyszalnosci(zdarzenia: &[Zdarzenie], tlo: &[f64], dur: f64) -> Raport {
    let (prog, przerwy) = przerwy_w_tle(tlo);
    let mut wiersze = Vec::new();
    for z in zdarzenia {
        let env = if z.env.is_empty() { vec![-100.0] } else { z.env.clone() };
        let mut k = 0usize;
        for i in 1..env.len() {
            if env[i] > env[k] {
                k = i;
            }
        }
        let szczyt = env[k];
        let start_i = k.saturating_sub(5);
        let end_i = (k + 46).min(env.len());
        let cialo: Vec<usize> = (start_i..end_i).filter(|&i| env[i] >= szczyt - 10.0).collect();
        let t0 = edytor::zaokraglij_do_int(z.start * 100.0);
        let fx: Vec<f64> = cialo.iter().map(|&i| env[i]).collect();
        let bg: Vec<f64> = cialo
            .iter()
            .map(|&i| {
                let idx = t0 + i as i64;
                if idx >= 0 && (idx as usize) < tlo.len() {
                    tlo[idx as usize]
                } else {
                    -100.0
                }
            })
            .collect();
        let sfx_db = srednia_db(&fx);
        let tlo_db = srednia_db(&bg);
        let zapas = sfx_db - tlo_db;
        let w_przerwie = tlo_db < prog;
        let t_szczyt = edytor::zaokraglij(z.start + k as f64 / 100.0, 2);
        let ocena = if szczyt < SLUCH_OBECNY {
            "brak"
        } else if w_przerwie || zapas >= SLUCH_CZYSTO {
            "czysto"
        } else if zapas >= SLUCH_MASKA {
            "slychac"
        } else {
            "zagluszony"
        };
        let mut porada: Option<String> = None;
        let przesun = z.rola.is_empty() || z.rola.iter().any(|r| SLUCH_PRZESUN.contains(&r.as_str()));
        let przejscie = z.rola.iter().any(|r| r == "ruch" || r == "przejscie");
        let blisko: Vec<f64> = przerwy
            .iter()
            .map(|(a, _)| *a)
            .filter(|a| (*a + 0.05 - t_szczyt).abs() <= 0.6)
            .collect();
        if ocena != "brak"
            && !blisko.is_empty()
            && przesun
            && (ocena == "zagluszony" || (ocena == "slychac" && przejscie))
        {
            let mut best = blisko[0];
            let mut best_d = (best - t_szczyt).abs();
            for &a in blisko.iter().skip(1) {
                let d = (a - t_szczyt).abs();
                if d < best_d {
                    best = a;
                    best_d = d;
                }
            }
            porada = Some(format!("przesuń szczyt na {:.2} s (cisza w tle)", best + 0.05));
        } else if ocena == "zagluszony" || ocena == "brak" {
            let gl = z.glosnosc.filter(|v| *v != 0.0).unwrap_or(1.0);
            let g = gl * 10f64.powf(((SLUCH_MASKA - zapas).max(SLUCH_OBECNY - szczyt) + 1.0) / 20.0);
            porada = Some(if g <= 2.0 {
                format!("głośniej: {g:.2}")
            } else {
                "za cicho nawet przy głośności 2: zmień efekt albo ścisz tło w tej chwili".to_owned()
            });
        }
        wiersze.push(WierszOceny {
            id: z.id.clone(),
            nazwa: z.nazwa.clone(),
            t: t_szczyt,
            szczyt_db: edytor::zaokraglij(szczyt, 1),
            efekt_db: edytor::zaokraglij(sfx_db, 1),
            tlo_db: edytor::zaokraglij(tlo_db, 1),
            zapas_db: edytor::zaokraglij(zapas, 1),
            ocena: ocena.to_owned(),
            porada,
            rola: z.rola.clone(),
        });
    }
    let n = wiersze.len();
    let czysto = wiersze.iter().filter(|w| w.ocena == "czysto").count();
    let slychac = wiersze.iter().filter(|w| w.ocena == "slychac").count();
    let zagluszony = wiersze.iter().filter(|w| w.ocena == "zagluszony").count();
    let brak = wiersze.iter().filter(|w| w.ocena == "brak").count();
    let wymagane_czysto = 3i64.max((dur / SLUCH_CZYSTE_NA).ceil() as i64).min(n as i64) as usize;
    let mut bledy = Vec::new();
    if brak > 0 {
        bledy.push(format!(
            "{brak} efekt(ów) prawie bez dźwięku (szczyt poniżej {} dBFS)",
            py_g(SLUCH_OBECNY)
        ));
    }
    if n > 0 && zagluszony as f64 > SLUCH_ZAGLUSZONE_MAX * n as f64 {
        bledy.push(format!("zagłuszonych {zagluszony} z {n} (najwyżej połowa)"));
    }
    if czysto < wymagane_czysto {
        bledy.push(format!(
            "czysto słyszalnych {czysto}, potrzeba {wymagane_czysto} (max(3, długość/30 s)): połóż efekty w cichych miejscach tła (jest ich {}) albo podnieś głośność",
            przerwy.len()
        ));
    }
    let ok = bledy.is_empty();
    Raport {
        efekty: wiersze,
        czysto,
        slychac,
        zagluszony,
        brak,
        wymagane_czysto,
        prog_przerwy_db: edytor::zaokraglij(prog, 1),
        przerwy: przerwy
            .iter()
            .map(|(a, b)| (edytor::zaokraglij(*a, 2), edytor::zaokraglij(*b, 2)))
            .collect(),
        dlugosc: edytor::zaokraglij(dur, 2),
        ok,
        bledy,
    }
}

struct TmpDir(PathBuf);

impl Drop for TmpDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn utworz_tmp(prefix: &str, base: Option<&Path>) -> Result<TmpDir, BladSkryptu> {
    const ZNAKI: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789_";
    let katalog = match base {
        Some(b) => b.to_path_buf(),
        None => std::env::temp_dir(),
    };
    for _ in 0..10_000 {
        let mut buf = [0u8; 8];
        if getrandom::getrandom(&mut buf).is_err() {
            let t = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0)
                ^ (std::process::id() as u64);
            for (i, b) in buf.iter_mut().enumerate() {
                *b = ((t >> (i * 7)) & 0xff) as u8;
            }
        }
        let nazwa: String = buf.iter().map(|b| ZNAKI[(*b as usize) % ZNAKI.len()] as char).collect();
        let p = zlacz(&katalog, &format!("{prefix}{nazwa}"));
        match fs::create_dir(&p) {
            Ok(()) => {
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o700));
                }
                return Ok(TmpDir(p));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(BladSkryptu::from(Blad::systemu(e, &p))),
        }
    }
    Err(traceback("FileExistsError", "No usable temporary directory name found"))
}

fn tlo_projektu(film: &Path, proj: &Dane, efekty_src: &HashSet<String>) -> Result<Vec<f64>, BladSkryptu> {
    let _ = film;
    let mut wej = proj.clone();
    wej.set("texts", Dane::List(Vec::new()));
    let mut p = edytor::normalize(&wej, &mut |s: &str| resolve(s))?;
    p.set("texts", Dane::List(Vec::new()));
    let audio: Vec<Dane> = lista_z(&p, "audio")
        .into_iter()
        .filter(|m| !efekty_src.contains(&edytor::tekst_opcji(m.get("src"))))
        .collect();
    p.set("audio", Dane::List(audio));
    let canvas = p.get("canvas").cloned().unwrap_or_else(Dane::pusty);
    let w = edytor::float_or(canvas.get("w"), 1920.0);
    let h = edytor::float_or(canvas.get("h"), 1080.0);
    let h_nowe = 16i64.max(edytor::zaokraglij_do_int(64.0 * h / w / 2.0) * 2);
    let mut nowy_canvas = canvas;
    nowy_canvas.set("w", Dane::Int(64));
    nowy_canvas.set("h", Dane::Int(h_nowe));
    p.set("canvas", nowy_canvas);
    let mut info_src: IndexMap<String, Dane> = IndexMap::new();
    for c in lista_z(&p, "clips") {
        if c.get("kind").and_then(Dane::as_str) == Some("video") {
            let src = edytor::tekst_opcji(c.get("src"));
            info_src.insert(src.clone(), util::probe_edytor(&sciezka(&src)));
        }
    }
    let mut has_audio: HashMap<String, bool> = HashMap::new();
    for (k, v) in &info_src {
        has_audio.insert(k.clone(), v.get("audio").is_some_and(Dane::prawda));
    }
    let mut szum: HashMap<String, f64> = HashMap::new();
    let szum_zakresy = edytor::szum_zakresy(&p);
    if let Some(m) = szum_zakresy.jako_dict() {
        for (s, v) in m {
            let l = v.jako_lista();
            let od = edytor::float_or(l.and_then(|l| l.first()), 0.0);
            let dl = edytor::float_or(l.and_then(|l| l.get(1)), 0.0);
            let cmd = edytor::szum_cmd(Path::new(s), &ffmpeg_bin(), od, dl);
            let r = uruchom_capture(&cmd)?;
            if proces::kod(r.status) == 0
                && let Some(w) = edytor::szum_z_logu(&String::from_utf8_lossy(&r.stderr))
            {
                szum.insert(s.clone(), w);
            }
        }
    }
    let tmp = utworz_tmp("slychac-", None)?;
    let out = zlacz(&tmp.0, "tlo.mov");
    let kod = koder_wideo_render(64, h_nowe)?;
    let opcje = OpcjeBuild {
        ffmpeg: "ffmpeg",
        karaoke: None,
        typo: None,
        maska: None,
        sdr: None,
        szum: Some(&szum),
    };
    let ctx = util::kontekst_edytora();
    let mut cmd = edytor::build_command(&p, &has_audio, &[], &out, &opcje, &kod, &ctx)?;
    let i = cmd
        .iter()
        .position(|x| x == "-c:a")
        .ok_or_else(|| traceback("ValueError", "'-c:a' is not in list"))?;
    let start = i + 1;
    if start > cmd.len() {
        return Err(traceback("ValueError", "'-c:a' is not in list"));
    }
    let end = (i + 4).min(cmd.len());
    cmd.splice(start..end, ["pcm_s16le".to_owned()]);
    let r = uruchom_capture(&cmd)?;
    if proces::kod(r.status) != 0 {
        let stderr = String::from_utf8_lossy(&r.stderr);
        return Err(BladSkryptu::SystemExit(format!(
            "ffmpeg (tło bez efektów): {}",
            ostatnia_linia_lub(&stderr, "błąd")
        )));
    }
    let pcm = pcm_mono(&out, 0.0, None, SLUCH_SR)?;
    Ok(obwiednia_db(&pcm, SLUCH_SR))
}

fn zdarzenia_projektu(film: &Path, proj: &Dane) -> Result<Vec<Zdarzenie>, BladSkryptu> {
    let _ = film;
    let katalog = edytor::dzwieki_katalog(dzwieki_dir().as_deref());
    let mut kat: HashMap<String, Dane> = HashMap::new();
    for d in lista_z(&katalog, "dzwieki") {
        let k = d.get("kat").map(Dane::tekst).unwrap_or_default();
        if k != "muzyka" {
            let id = edytor::tekst_opcji(d.get("id"));
            kat.insert(id, d);
        }
    }
    let mut out = Vec::new();
    for m in lista_z(proj, "audio") {
        let src_s = match m.get("src") {
            Some(v) if v.prawda() => v.tekst(),
            _ => String::new(),
        };
        let src = resolve(&src_s);
        let Some(src) = src else { continue };
        if edytor::nazwa_rodzica(&src) != edytor::DZWIEKI_DIR {
            continue;
        }
        let stem = edytor::rdzen_sciezki(&src);
        let Some(w) = kat.get(&stem) else { continue };
        let od = match m.get("in") {
            Some(v) if v.prawda() => edytor::float_or(Some(v), 0.0),
            _ => 0.0,
        };
        let do_ = match m.get("out") {
            Some(v) if v.prawda() => edytor::float_or(Some(v), 0.0),
            _ => 0.0,
        };
        let vol = match m.get("volume") {
            None => 1.0,
            Some(v) if v.prawda() => edytor::float_or(Some(v), 0.0),
            Some(_) => 0.0,
        };
        let x = pcm_mono(&src, od, Some(0.05f64.max(do_ - od)), SLUCH_SR)?;
        let env_baza = obwiednia_db(&x, SLUCH_SR);
        let env: Vec<f64> = env_baza
            .into_iter()
            .map(|v| if vol > 0.0 { v + 20.0 * vol.log10() } else { -100.0 })
            .collect();
        let start = match m.get("start") {
            Some(v) if v.prawda() => edytor::float_or(Some(v), 0.0),
            _ => 0.0,
        };
        let rola: Vec<String> = w
            .get("rola")
            .and_then(Dane::as_lista)
            .map(|l| l.iter().map(Dane::tekst).collect())
            .unwrap_or_default();
        out.push(Zdarzenie {
            id: m.get("id").and_then(Dane::as_str).map(str::to_owned),
            nazwa: w.get("id").map(Dane::tekst),
            start,
            env,
            glosnosc: Some(vol),
            rola,
            src: Some(edytor::tekst_sciezki(&src)),
        });
    }
    Ok(out)
}

fn zdarzenia_cues(cues: &Path, sound: &Path) -> Result<Vec<Zdarzenie>, BladSkryptu> {
    let tekst = przenosne::czytaj_tekst(cues, Kodowanie::Utf8, 10)?;
    let v = parsuj_json(&tekst)?;
    let lista = match v {
        Value::Array(a) => a,
        _ => {
            return Err(traceback("TypeError", "'dict' object is not iterable"));
        }
    };
    let tmp = utworz_tmp("cues-", None)?;
    let uri = as_uri(sound);
    let uri_json = serde_json::to_string(&uri).unwrap_or_else(|_| "\"\"".to_owned());
    let js = format!(
        "import {{ mix }} from {uri_json}; import fs from 'node:fs';const cues = JSON.parse(fs.readFileSync(process.env.CUES, 'utf8'));cues.forEach((c, i) => {{ const [L, R] = mix([{{ ...c, t: 0 }}], (c.dur || 1.5) + 0.6);const m = new Float32Array(L.length); for (let k = 0; k < L.length; k++) m[k] = (L[k] + R[k]) / 2;fs.writeFileSync(`${{process.env.OUT}}/c${{i}}.f32`, Buffer.from(m.buffer)); }});"
    );
    let out = Command::new(narzedzia::node_program())
        .arg("--input-type=module")
        .arg("-e")
        .arg(&js)
        .env("CUES", edytor::tekst_sciezki(cues))
        .env("OUT", edytor::tekst_sciezki(&tmp.0))
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("node"))))?;
    if proces::kod(out.status) != 0 {
        let stderr = String::from_utf8_lossy(&out.stderr);
        return Err(BladSkryptu::SystemExit(format!(
            "node sound.mjs: {}",
            ostatnia_linia_lub(&stderr, "błąd")
        )));
    }
    let mut wynik = Vec::new();
    for (i, c) in lista.iter().enumerate() {
        let Some(obj) = c.as_object() else { continue };
        let sfx_val = obj.get("sfx");
        let sfx = match sfx_val {
            Some(v) if prawdziwa(v) => value_tekst(v),
            _ => "pop".to_owned(),
        };
        let start = match obj.get("t") {
            Some(v) if prawdziwa(v) => wartosc_f64(v)?,
            _ => 0.0,
        };
        let vol = match obj.get("vol") {
            Some(v) => wartosc_f64(v)?,
            None => 0.5,
        };
        let rola = CUE_ROLA
            .iter()
            .find_map(|(k, r)| (*k == sfx.as_str()).then_some(*r))
            .unwrap_or("klik")
            .to_owned();
        let plik = zlacz(&tmp.0, &format!("c{i}.f32"));
        let dane = fs::read(&plik).map_err(|e| BladSkryptu::from(Blad::systemu(e, &plik)))?;
        let mut x = Vec::with_capacity(dane.len() / 4);
        for ch in dane.as_chunks::<4>().0 {
            let b = [ch[0], ch[1], ch[2], ch[3]];
            let f = if cfg!(target_endian = "big") {
                f32::from_be_bytes(b)
            } else {
                f32::from_le_bytes(b)
            };
            x.push(f as f64);
        }
        wynik.push(Zdarzenie {
            id: Some(format!("cue {}", i + 1)),
            nazwa: Some(sfx),
            start,
            env: obwiednia_db(&x, 48000),
            glosnosc: Some(vol),
            rola: vec![rola],
            src: None,
        });
    }
    Ok(wynik)
}

fn wypisz_slychac(nazwa: &str, r: &Raport) -> i32 {
    let znak = |o: &str| match o {
        "czysto" => "✓",
        "slychac" => "·",
        _ => "✗",
    };
    let opis = |o: &str| match o {
        "czysto" => "czysto",
        "slychac" => "słychać",
        "zagluszony" => "zagłuszony",
        _ => "prawie bez dźwięku",
    };
    println!(
        "{nazwa}: {} efektów · ciche miejsca tła (oddech, pauza muzyki) od {} s: {} (tło poniżej {} dBFS)",
        r.efekty.len(),
        py_g(SLUCH_PRZERWA),
        r.przerwy.len(),
        py_g(r.prog_przerwy_db)
    );
    let mut posortowane: Vec<&WierszOceny> = r.efekty.iter().collect();
    posortowane.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap_or(std::cmp::Ordering::Equal));
    for w in posortowane {
        let nazwa_w = w.nazwa.as_deref().unwrap_or("None");
        let mut linia = format!(
            "  {} {:6.2} s  {:<20} {:+5.1} dB względem tła  {}",
            znak(&w.ocena),
            w.t,
            nazwa_w,
            w.zapas_db,
            opis(&w.ocena)
        );
        if let Some(p) = w.porada.as_deref().filter(|p| !p.is_empty()) {
            linia.push_str(&format!("  → {p}"));
        }
        println!("{linia}");
    }
    println!(
        "Czysto {}, słychać {}, zagłuszone {}, bez dźwięku {} (czysto potrzeba {}).",
        r.czysto, r.slychac, r.zagluszony, r.brak, r.wymagane_czysto
    );
    for b in &r.bledy {
        println!("✗ {b}");
    }
    println!("Wynik: {}", if r.ok { "OK" } else { "DO POPRAWY" });
    if r.ok { 0 } else { 1 }
}

fn cmd_slychac(film_param: Option<&Path>, pola: &Map<String, Value>, argv: &[String]) -> Result<i32, BladSkryptu> {
    let _ = argv;
    let cues = arg_tekst(pola, "cues").filter(|s| !s.is_empty());
    let bed = arg_tekst(pola, "bed").filter(|s| !s.is_empty());
    let film_raw = pola.get("film").and_then(Value::as_str).map(str::to_owned);
    let json_out = arg_tekst(pola, "json").filter(|s| !s.is_empty());
    let (zd, tlo, dur, nazwa) = if let Some(cues_str) = cues {
        let ma_film = film_raw.as_deref().is_some_and(|s| !s.is_empty());
        if bed.is_none() && !ma_film {
            return Err(BladSkryptu::SystemExit(
                "film z kodu: --cues cues.json --bed glos.wav (podkład z głosem, ten sam co dla sound.mjs)".to_owned(),
            ));
        }
        let sound = match arg_tekst(pola, "sound").filter(|s| !s.is_empty()) {
            Some(s) => sciezka(&s),
            None => {
                let baza = std::env::var("ANIM")
                    .ok()
                    .filter(|s| !s.is_empty())
                    .map(|s| sciezka(&s))
                    .unwrap_or_else(|| narzedzia::ANIMACJA_SKILL.as_path().to_path_buf());
                zlacz(&baza, "scripts/sound.mjs")
            }
        };
        if !sound.is_file() {
            return Err(BladSkryptu::SystemExit(format!(
                "brak sound.mjs ({}): jarvo skrypt narzedzia instaluj animacja",
                edytor::tekst_sciezki(&sound)
            )));
        }
        let zd = zdarzenia_cues(&sciezka(&cues_str), &sound)?;
        let mut dur = if let Some(f) = film_raw.as_deref().filter(|s| !s.is_empty()) {
            match util::probe_edytor(&sciezka(f)).get("duration") {
                Some(v) if v.prawda() => edytor::float_or(Some(v), 0.0),
                _ => 0.0,
            }
        } else {
            0.0
        };
        let bed_vol = arg_f64_lub(pola, "bed_vol", 0.5);
        let bed_at = arg_f64_lub(pola, "bed_at", 0.0);
        let mut tlo: Vec<f64> = Vec::new();
        if let Some(bed_str) = &bed {
            if bed_vol <= 0.0 {
                return Err(traceback("ValueError", "math domain error"));
            }
            let pcm = pcm_mono(&sciezka(bed_str), 0.0, None, SLUCH_SR)?;
            let bed_env: Vec<f64> = obwiednia_db(&pcm, SLUCH_SR)
                .into_iter()
                .map(|v| v + 20.0 * bed_vol.log10())
                .collect();
            let ile = edytor::zaokraglij_do_int(bed_at * 100.0);
            if ile > 0 {
                tlo.extend(std::iter::repeat_n(-100.0, ile as usize));
            }
            tlo.extend(bed_env);
        }
        if dur == 0.0 {
            let mut max_dur = tlo.len() as f64 / 100.0;
            for z in &zd {
                max_dur = max_dur.max(z.start + z.env.len() as f64 / 100.0);
            }
            dur = max_dur;
        }
        let count = edytor::zaokraglij_do_int(dur * 100.0).max(0) as usize;
        tlo.resize(count, -100.0);
        let nazwa = edytor::nazwa_sciezki(&sciezka(&cues_str));
        (zd, tlo, dur, nazwa)
    } else {
        if film_raw.as_deref().is_none_or(|s| s.is_empty()) {
            return Err(BladSkryptu::SystemExit(
                "podaj film projektu (albo --cues i --bed dla filmu z kodu)".to_owned(),
            ));
        }
        let film = match film_param {
            Some(f) => f.to_path_buf(),
            None => edytor::resolve_sciezki(&sciezka(film_raw.as_deref().unwrap_or(""))),
        };
        let proj = load(&film)?;
        let zd = zdarzenia_projektu(&film, &proj)?;
        if zd.is_empty() {
            println!("Na osi nie ma efektów z biblioteki (jarvo skrypt projekt dzwieki, dodaj-dzwiek).");
            return Ok(0);
        }
        let efekty_src: HashSet<String> = zd.iter().filter_map(|z| z.src.clone()).collect();
        let tlo = tlo_projektu(&film, &proj, &efekty_src)?;
        let dur = tlo.len() as f64 / 100.0;
        let nazwa = edytor::nazwa_sciezki(&film);
        (zd, tlo, dur, nazwa)
    };
    let r = ocena_slyszalnosci(&zd, &tlo, dur);
    if let Some(json_path) = json_out {
        let tekst = edytor::json_dumps(&r.jako_dane(), Some(1), false);
        let tekst = if cfg!(windows) {
            tekst.replace('\n', "\r\n")
        } else {
            tekst
        };
        let p = sciezka(&json_path);
        fs::write(&p, tekst.as_bytes()).map_err(|e| BladSkryptu::from(Blad::systemu(e, &p)))?;
    }
    Ok(wypisz_slychac(&nazwa, &r))
}

fn wyodrebnij_plik(film: &Path, src: &Path) -> Result<PathBuf, BladSkryptu> {
    let info = util::probe_edytor(src);
    if !info.get("audio").is_some_and(Dane::prawda) {
        return Err(BladSkryptu::SystemExit(format!(
            "ten film nie ma dźwięku: {}",
            edytor::nazwa_sciezki(src)
        )));
    }
    let dest = edytor::wyodrebnij_cel(film, src);
    let trzeba = if !dest.is_file() {
        true
    } else {
        match (
            fs::metadata(&dest).and_then(|m| m.modified()),
            fs::metadata(src).and_then(|m| m.modified()),
        ) {
            (Ok(dt), Ok(st)) => dt < st,
            _ => true,
        }
    };
    if trzeba {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| BladSkryptu::from(Blad::systemu(e, parent)))?;
        }
        let acodec = info.get("acodec").and_then(Dane::as_str);
        // Do pliku obok: urwany ffmpeg nie zostawia uciętego dźwięku pod docelową nazwą.
        let tmp = dest.with_file_name(format!(".{}.{}", std::process::id(), edytor::nazwa_sciezki(&dest)));
        let cmd = edytor::wyodrebnij_cmd(src, &tmp, acodec, "ffmpeg");
        let r = uruchom_capture(&cmd)?;
        if proces::kod(r.status) == 0 {
            przenosne::zamien(&tmp, &dest).map_err(|e| BladSkryptu::from(Blad::systemu2(e, &tmp, &dest)))?;
        } else {
            let _ = fs::remove_file(&tmp);
            let stderr = String::from_utf8_lossy(&r.stderr);
            return Err(BladSkryptu::SystemExit(format!(
                "ffmpeg: {}",
                ostatnia_linia_lub(&stderr, "błąd")
            )));
        }
    }
    Ok(dest)
}

fn cmd_wyodrebnij(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    if let Some(plik) = arg_tekst(pola, "plik").filter(|s| !s.is_empty()) {
        let Some(src) = resolve(&plik) else {
            return Err(BladSkryptu::SystemExit(format!("to nie film: {plik}")));
        };
        if edytor::media_kind(&src) != Some("video") {
            return Err(BladSkryptu::SystemExit(format!("to nie film: {plik}")));
        }
        let dest = wyodrebnij_plik(film, &src)?;
        let start = arg_f64(pola, "start").unwrap_or(0.0);
        let zanik = zanik_arg_z_pola(pola);
        let (_, item) = dodaj_plik_audio(&mut proj, &dest, start, 1.0, &zanik, 0.0, None)?;
        save(film, &mut proj)?;
        let id_item = edytor::tekst_opcji(item.get("id"));
        let start_out = edytor::float_or(item.get("start"), 0.0);
        let dl = edytor::float_or(item.get("out"), 0.0) - edytor::float_or(item.get("in"), 0.0);
        println!(
            "Dodano dźwięk filmu [{id_item}] {} od {start_out:.2} s ({dl:.2} s)",
            edytor::nazwa_sciezki(&src)
        );
        return Ok(0);
    }
    let Some(id) = arg_tekst(pola, "id").filter(|s| !s.is_empty()) else {
        return Err(BladSkryptu::SystemExit(
            "podaj id klipu (z `pokaz`) albo --plik".to_owned(),
        ));
    };
    let lay = edytor::layout_clips(&lista_z(&proj, "clips"));
    let Some((c, s)) = lay
        .iter()
        .find(|(c, _, _)| c.get("id").and_then(Dane::as_str) == Some(id.as_str()))
        .map(|(c, s, _)| (c.clone(), *s))
    else {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma klipu {id} (lista: jarvo skrypt projekt pokaz)"
        )));
    };
    let src = sciezka(&edytor::tekst_opcji(c.get("src")));
    if c.get("kind").and_then(Dane::as_str) == Some("image") || edytor::media_kind(&src) != Some("video") {
        return Err(BladSkryptu::SystemExit("zdjęcie nie ma dźwięku".to_owned()));
    }
    let sp = predkosc_elementu(&c)?;
    if (sp - 1.0).abs() > 1e-6 {
        return Err(BladSkryptu::SystemExit(
            "klip ma zmienione tempo: wyodrębnienie działa przy tempie 1× (dźwięk audio nie zmienia tempa)".to_owned(),
        ));
    }
    if c.get("muted").is_some_and(Dane::prawda) {
        return Err(BladSkryptu::SystemExit(
            "klip jest wyciszony: najpierw `dzwiek <film> <id> --wlacz`, jeśli chcesz jego dźwięk".to_owned(),
        ));
    }
    let dest = wyodrebnij_plik(film, &src)?;
    let mut item = Dane::pusty();
    item.set("id", Dane::Str(new_id("a")));
    item.set("src", Dane::Str(edytor::tekst_sciezki(&dest)));
    item.set("start", Dane::Float(edytor::zaokraglij(s, 4)));
    item.set("in", c.get("in").cloned().unwrap_or(Dane::Float(0.0)));
    item.set("out", c.get("out").cloned().unwrap_or(Dane::Float(0.0)));
    item.set("volume", c.get("volume").cloned().unwrap_or(Dane::Int(1)));
    for k in ["fadeIn", "fadeOut"] {
        if let Some(v) = c.get(k).filter(|v| v.prawda()) {
            item.set(k, v.clone());
        }
    }
    let id_item = edytor::tekst_opcji(item.get("id"));
    lista_mut(&mut proj, "audio")?.push(item);
    for x in lista_mut(&mut proj, "clips")? {
        if x.get("id").and_then(Dane::as_str) == Some(id.as_str()) {
            x.set("muted", Dane::Bool(true));
        }
    }
    save(film, &mut proj)?;
    println!("Dźwięk klipu [{id}] jest teraz osobnym audio [{id_item}] od {s:.2} s; klip wyciszony");
    Ok(0)
}

fn cmd_lektor(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let tekst = arg_tekst_wymagany(pola, "tekst")?
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    if tekst.is_empty() {
        return Err(BladSkryptu::SystemExit("pusty tekst lektora".to_owned()));
    }
    let glos = arg_tekst(pola, "glos")
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| edytor::GLOSY[0].to_owned());
    let tempo_dane = match arg_tekst(pola, "tempo") {
        Some(t) => Dane::Str(t),
        None => Dane::Null,
    };
    let tempo = edytor::tempo_tts(&tempo_dane);
    let mut proj = load(film)?;
    let dest = edytor::lektor_cel(film, &tekst, &glos, &tempo);
    if !dest.is_file() {
        let item = json!({"text": tekst.clone(), "voice": glos.clone(), "rate": tempo.clone()});
        let sp_lista = wideo_lib::speak_many(&[item], 4)?;
        let Some(sp) = sp_lista.into_iter().next() else {
            return Err(traceback("IndexError", "list index out of range"));
        };
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| BladSkryptu::from(Blad::systemu(e, parent)))?;
        }
        fs::copy(&sp.audio, &dest).map_err(|e| BladSkryptu::from(Blad::systemu2(e, &sp.audio, &dest)))?;
        let words: Vec<Value> = sp
            .words
            .iter()
            .map(|w| {
                json!({
                    "start": w.start,
                    "end": w.end,
                    "text": w.text,
                    "podzial": w.podzial,
                })
            })
            .collect();
        wideo_lib::write_json(&dest.with_extension("slowa.json"), &Value::Array(words))?;
    }
    let start = arg_f64_lub(pola, "start", 0.0);
    let zanik = zanik_arg_z_pola(pola);
    let (_, item) = dodaj_plik_audio(&mut proj, &dest, start, 1.0, &zanik, 0.0, None)?;
    save(film, &mut proj)?;
    let id_item = edytor::tekst_opcji(item.get("id"));
    let start_out = edytor::float_or(item.get("start"), 0.0);
    let dl = edytor::float_or(item.get("out"), 0.0) - edytor::float_or(item.get("in"), 0.0);
    println!(
        "Dodano lektora [{id_item}] {} od {start_out:.2} s ({dl:.2} s, {glos}, {tempo})",
        edytor::nazwa_sciezki(&dest)
    );
    Ok(0)
}

fn cmd_usun(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let proj = load(film)?;
    let id = arg_tekst_wymagany(pola, "id")?;
    for key in ["clips", "texts", "audio"] {
        let items = lista_z(&proj, key);
        if items
            .iter()
            .any(|x| x.get("id").and_then(Dane::as_str) == Some(id.as_str()))
        {
            if key == "clips" && items.len() == 1 {
                return Err(BladSkryptu::SystemExit(
                    "to jedyny klip: projekt musi mieć choć jeden".to_owned(),
                ));
            }
            let nowe: Vec<Dane> = items
                .into_iter()
                .filter(|x| x.get("id").and_then(Dane::as_str) != Some(id.as_str()))
                .collect();
            let mut nowy = proj.clone();
            nowy.set(key, Dane::List(nowe));
            if key == "clips" {
                let kopia = edytor::remap_times(&proj, &nowy);
                nowy = kopia;
            }
            save(film, &mut nowy)?;
            println!("Usunięto {id}");
            return Ok(0);
        }
    }
    Err(BladSkryptu::SystemExit(format!(
        "nie ma elementu {id} (sprawdź `pokaz`)"
    )))
}

// ------------------------------------------------------------------ eksport NLE

struct EdytorProjektu {
    ctx: edytor::Kontekst,
}

impl eksport_nle::Edytor for EdytorProjektu {
    type Blad = Blad;

    fn normalize(&mut self, projekt: &Value) -> Result<Value, Blad> {
        let dane = edytor::dane_z_json(projekt);
        let wynik = edytor::normalize(&dane, &mut |s: &str| resolve(s))?;
        Ok(edytor::json_z_dane(&wynik))
    }

    fn resolve(&mut self, s: &str) -> Result<Option<PathBuf>, Blad> {
        Ok(resolve(s))
    }

    /// `normalize` oddaje źródła jako tekst JSON, więc porównanie też idzie na tekście.
    fn resolve_wartosc(&mut self, s: &str) -> Result<Option<eksport_nle::WartoscSciezki>, Blad> {
        Ok(resolve(s).map(|p| eksport_nle::WartoscSciezki::Napis(edytor::tekst_sciezki(&p))))
    }

    fn layout_clips(&mut self, clips: &[Value]) -> Result<Vec<(Value, f64, f64)>, Blad> {
        let dane: Vec<Dane> = clips.iter().map(edytor::dane_z_json).collect();
        Ok(edytor::layout_clips(&dane)
            .into_iter()
            .map(|(c, s, e)| (edytor::json_z_dane(&c), s, e))
            .collect())
    }

    fn is_filler(&mut self, slowo: &str) -> Result<bool, Blad> {
        Ok(edytor::is_filler(slowo))
    }

    fn speech_path(&mut self, src: &Path) -> Result<PathBuf, Blad> {
        Ok(edytor::speech_path(src))
    }

    fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), Blad> {
        edytor::zapisz_atomowo(cel, tekst)
    }

    fn kolor_lut_plik(&mut self, raw: &Value) -> Result<Option<PathBuf>, Blad> {
        let dane = edytor::dane_z_json(raw);
        edytor::kolor_lut_plik(Some(&dane), None, &self.ctx)
    }

    fn info(&mut self, src: &Path) -> Result<Value, Blad> {
        Ok(edytor::json_z_dane(&util::probe_edytor(src)))
    }
}

fn blad_nle(blad: Blad) -> BladSkryptu {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::Projekt,
            tekst,
        } => BladSkryptu::SystemExit(format!("BŁĄD: {tekst}")),
        inne => inne.into(),
    }
}

fn cmd_eksport_nle(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let name = edytor::nazwa_sciezki(film);
    let (proj, nazwa) = if name.ends_with(".edycja.json") {
        let tekst = przenosne::czytaj_tekst(film, Kodowanie::Utf8, 10)?;
        let proj = json_dane(&tekst)?;
        let nazwa = name[..name.len() - ".edycja.json".len()].to_owned();
        (proj, nazwa)
    } else {
        (load(film)?, edytor::rdzen_sciezki(film))
    };
    let format = arg_tekst_wymagany(pola, "format")?;
    let out_arg = arg_tekst(pola, "out").filter(|s| !s.is_empty());
    let proj_val = edytor::json_z_dane(&proj);
    let mut adapter = EdytorProjektu {
        ctx: util::kontekst_edytora(),
    };
    let o = match eksport_nle::os_nle(&proj_val, &mut adapter, &nazwa) {
        Ok(o) => o,
        Err(e) => return Err(blad_nle(e)),
    };
    if format == "folder" {
        let cel = match &out_arg {
            Some(o) => sciezka(o),
            None => edytor::z_nazwa(film, &format!("{nazwa}-nle")),
        };
        eksport_nle::folder_przekazania(&o, &cel, arg_flaga(pola, "kopie"), &mut adapter).map_err(blad_nle)?;
        println!(
            "Folder przekazania: {} (co nie przechodzi 1:1: {})",
            edytor::tekst_sciezki(&cel),
            edytor::tekst_sciezki(&zlacz(&cel, "NOTATKA.txt"))
        );
    } else {
        let sufiks = eksport_nle::OBOK_FILMU
            .iter()
            .find_map(|(f, s)| (*f == format.as_str()).then_some(*s))
            .unwrap_or("");
        let cel = match &out_arg {
            Some(o) => sciezka(o),
            None => edytor::z_nazwa(film, &format!("{nazwa}{sufiks}")),
        };
        let cel = eksport_nle::zapisz(&o, &format, &cel, &mut adapter).map_err(blad_nle)?;
        println!("{format}: {}", edytor::tekst_sciezki(&cel));
        if format == "rozdzialy" {
            let tekst = eksport_nle::rozdzialy_tekst(&o).map_err(blad_nle)?;
            print!("{tekst}");
        }
    }
    let ostrzezenie = if format == "rozdzialy" || format == "folder" {
        eksport_nle::ostrzezenie_rozdzialow(&o).map_err(blad_nle)?
    } else {
        None
    };
    let mut braki: Vec<Value> = o.get("braki").and_then(Value::as_array).cloned().unwrap_or_default();
    if let Some(w) = ostrzezenie {
        braki.push(Value::String(w));
    }
    for b in braki {
        if prawdziwa(&b) {
            println!("  nie 1:1: {}", value_tekst(&b));
        }
    }
    Ok(0)
}

fn cmd_sprawdz(film: &Path, _pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let proj = load(film)?;
    match edytor::normalize(&proj, &mut |s: &str| resolve(s)) {
        Ok(p) => {
            let canvas = p.get("canvas").cloned().unwrap_or_else(Dane::pusty);
            println!(
                "OK: {} klipów, {} tekstów, {} ścieżek audio, {:.2} s, {}×{} @ {} fps",
                lista_z(&p, "clips").len(),
                lista_z(&p, "texts").len(),
                lista_z(&p, "audio").len(),
                edytor::float_or(p.get("duration"), 0.0),
                edytor::tekst_opcji(canvas.get("w")),
                edytor::tekst_opcji(canvas.get("h")),
                edytor::tekst_opcji(canvas.get("fps"))
            );
            Ok(0)
        }
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Projekt,
            tekst,
        }) => {
            println!("BŁĄD: {tekst}");
            Ok(1)
        }
        Err(e) => Err(e.into()),
    }
}

// ------------------------------------------------------------------ render (ten sam silnik co „Eksportuj”)

pub(crate) fn ensure_playwright_komunikat(komunikat: &str) -> Result<String, BladSkryptu> {
    if !narzedzia::node_dostepny() || narzedzia::node_z_playwrightem().is_none() {
        return Err(BladSkryptu::SystemExit(format!(
            "{komunikat}: jarvo skrypt narzedzia instaluj html"
        )));
    }
    narzedzia::wymagaj_przegladarki()
}

pub(crate) fn ensure_playwright() -> Result<String, BladSkryptu> {
    ensure_playwright_komunikat("napisy renderuje przeglądarka")
}

pub(crate) struct Strona {
    dziecko: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    stderr: Option<ChildStderr>,
    zamknieta: bool,
    callbacki: HashMap<String, Box<dyn FnMut(Value) -> Value + Send>>,
}

impl Strona {
    fn wyslij(&mut self, cmd: &Value) -> Result<Value, BladSkryptu> {
        let tekst = serde_json::to_string(cmd).map_err(|e| traceback("TypeError", e.to_string()))?;
        self.stdin
            .write_all(tekst.as_bytes())
            .map_err(|e| traceback("BrokenPipeError", e.to_string()))?;
        self.stdin
            .write_all(b"\n")
            .map_err(|e| traceback("BrokenPipeError", e.to_string()))?;
        self.stdin
            .flush()
            .map_err(|e| traceback("BrokenPipeError", e.to_string()))?;
        loop {
            let mut linia = String::new();
            let n = self
                .stdout
                .read_line(&mut linia)
                .map_err(|e| traceback("OSError", e.to_string()))?;
            if n == 0 {
                let _ = self.dziecko.kill();
                let _ = self.dziecko.wait();
                let mut err = String::new();
                if let Some(mut e) = self.stderr.take() {
                    let _ = e.read_to_string(&mut err);
                }
                return Err(traceback(
                    "Error",
                    if err.is_empty() {
                        "przeglądarka zakończyła proces".to_owned()
                    } else {
                        err
                    },
                ));
            }
            let v: Value = serde_json::from_str(linia.trim())
                .map_err(|e| traceback("Error", format!("zły JSON od przeglądarki: {e}")))?;
            if v.get("op").and_then(Value::as_str) == Some("callback") {
                self.obsluz_callback(&v)?;
                continue;
            }
            if v.get("ok").and_then(Value::as_bool) == Some(true) {
                return Ok(v);
            }
            let err = v
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("błąd przeglądarki")
                .to_owned();
            return Err(traceback("Error", err));
        }
    }

    fn obsluz_callback(&mut self, v: &Value) -> Result<(), BladSkryptu> {
        let id = v.get("id").cloned().unwrap_or(Value::Null);
        let name = v.get("name").and_then(Value::as_str).unwrap_or("").to_owned();
        let args = v.get("args").cloned().unwrap_or(Value::Array(Vec::new()));
        let wynik = match self.callbacki.get_mut(&name) {
            Some(f) => Ok((*f)(args)),
            None => Err(format!("brak funkcji strony: {name}")),
        };
        let odp = match wynik {
            Ok(result) => json!({"op": "callback_result", "id": id, "ok": true, "result": result}),
            Err(error) => json!({"op": "callback_result", "id": id, "ok": false, "error": error}),
        };
        let tekst = serde_json::to_string(&odp).map_err(|e| traceback("TypeError", e.to_string()))?;
        self.stdin
            .write_all(tekst.as_bytes())
            .map_err(|e| traceback("BrokenPipeError", e.to_string()))?;
        self.stdin
            .write_all(b"\n")
            .map_err(|e| traceback("BrokenPipeError", e.to_string()))?;
        self.stdin
            .flush()
            .map_err(|e| traceback("BrokenPipeError", e.to_string()))?;
        Ok(())
    }

    pub(crate) fn expose_function<F>(&mut self, name: &str, f: F) -> Result<(), BladSkryptu>
    where
        F: FnMut(Value) -> Value + Send + 'static,
    {
        self.callbacki.insert(name.to_owned(), Box::new(f));
        self.wyslij(&json!({"op": "expose", "name": name}))?;
        Ok(())
    }

    pub(crate) fn evaluate(&mut self, js: &str, arg: Value) -> Result<Value, BladSkryptu> {
        let odp = self.wyslij(&json!({"op": "eval", "js": js, "arg": arg}))?;
        Ok(odp.get("result").cloned().unwrap_or(Value::Null))
    }

    pub(crate) fn zamknij(&mut self) {
        if self.zamknieta {
            return;
        }
        self.zamknieta = true;
        let _ = self.wyslij(&json!({"op": "close"}));
        let start = Instant::now();
        loop {
            match self.dziecko.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if start.elapsed() < Duration::from_secs(5) => {
                    std::thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = self.dziecko.kill();
                    let _ = self.dziecko.wait();
                    break;
                }
            }
        }
    }
}

impl Drop for Strona {
    fn drop(&mut self) {
        if !self.zamknieta {
            let _ = self.dziecko.kill();
            let _ = self.dziecko.wait();
        }
    }
}

pub(crate) fn strona(plany: Option<&[Dane]>) -> Result<Strona, BladSkryptu> {
    let napisy_path = napisy_js()
        .ok_or_else(|| BladSkryptu::SystemExit("brak edytor_napisy.js obok skryptu (przebuduj profil)".to_owned()))?;
    let exe = ensure_playwright()?;
    let napisy_js_tekst = przenosne::czytaj_tekst(&napisy_path, Kodowanie::Utf8, 10)?;
    let typo_js_tekst = match typo_js() {
        Some(p) => Some(przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?),
        None => None,
    };
    let env_map = wideo_lib::env_przegladarki(None)?;
    let mut env_val = Map::new();
    for (k, v) in env_map {
        env_val.insert(k, Value::String(v));
    }
    let plany_val = match plany {
        Some(list) => Value::Array(list.iter().map(edytor::json_z_dane).collect()),
        None => Value::Null,
    };
    let node = narzedzia::node_program();
    let node_modules = narzedzia::node_z_playwrightem().unwrap_or_default();
    let mut dziecko = Command::new(node.as_str())
        .arg("-e")
        .arg(NODE_DRIVER_JS)
        .env("NODE_PATH", edytor::tekst_sciezki(&node_modules))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(node.as_str()))))?;
    let stdin = dziecko
        .stdin
        .take()
        .ok_or_else(|| traceback("BrokenPipeError", "brak wejścia node"))?;
    let stdout = dziecko
        .stdout
        .take()
        .ok_or_else(|| traceback("BrokenPipeError", "brak wyjścia node"))?;
    let stderr = dziecko.stderr.take();
    let mut strona = Strona {
        dziecko,
        stdin,
        stdout: BufReader::new(stdout),
        stderr,
        zamknieta: false,
        callbacki: HashMap::new(),
    };
    let init = json!({
        "op": "init",
        "exe": exe,
        "env": Value::Object(env_val),
        "napisy_js": napisy_js_tekst,
        "typo_js": typo_js_tekst,
        "rodziny_js": RODZINY_JS,
        "plany": plany_val,
    });
    let odp = strona.wyslij(&init)?;
    let rodziny: Option<HashSet<String>> = if plany.is_some() {
        let mut set = HashSet::new();
        if let Some(arr) = odp.get("rodziny").and_then(Value::as_array) {
            for x in arr {
                if let Some(s) = x.as_str() {
                    set.insert(s.to_owned());
                }
            }
        } else {
            return Err(traceback("TypeError", "'NoneType' object is not iterable"));
        }
        Some(set)
    } else {
        None
    };
    let kroje = edytor::kroje_css(kroje_dir().as_deref(), rodziny.as_ref())?;
    if !kroje.is_empty() {
        strona.wyslij(&json!({"op": "style", "css": kroje}))?;
    }
    Ok(strona)
}

fn png_z_data_url(data: &str, dest: &Path) -> Result<PathBuf, BladSkryptu> {
    let Some((_, b64)) = data.split_once(',') else {
        return Err(traceback(
            "ValueError",
            "not enough values to unpack (expected 2, got 1)",
        ));
    };
    let dane = base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| traceback("binascii.Error", e.to_string()))?;
    fs::write(dest, &dane).map_err(|e| BladSkryptu::from(Blad::systemu(e, dest)))?;
    Ok(dest.to_path_buf())
}

fn text_pngs(
    texts: &[Dane],
    w: i64,
    h: i64,
    out_dir: &Path,
    hi: Option<&[i64]>,
    page: Option<&mut Strona>,
) -> Result<Vec<PathBuf>, BladSkryptu> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    let Some(page) = page else {
        let mut plan = Dane::pusty();
        plan.set("texts", Dane::List(texts.to_vec()));
        let plany = vec![plan];
        let mut pg = strona(Some(plany.as_slice()))?;
        let wynik = text_pngs(texts, w, h, out_dir, hi, Some(&mut pg))?;
        pg.zamknij();
        return Ok(wynik);
    };
    let hi_vec: Vec<i64> = match hi {
        Some(h) if !h.is_empty() => h.to_vec(),
        _ => vec![-1; texts.len()],
    };
    let mut paths = Vec::new();
    for (i, t) in texts.iter().enumerate() {
        let h_val = *hi_vec
            .get(i)
            .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
        let arg = json!([edytor::json_z_dane(t), w, h, h_val]);
        let data = page.evaluate(TEXT_PNG_JS, arg)?;
        let Some(data_str) = data.as_str() else {
            return Err(traceback(
                "AttributeError",
                "'NoneType' object has no attribute 'split'",
            ));
        };
        let nazwa = format!(
            "napis-{i}{}.png",
            if h_val < 0 {
                String::new()
            } else {
                format!("-slowo-{h_val}")
            }
        );
        paths.push(png_z_data_url(data_str, &zlacz(out_dir, &nazwa))?);
    }
    Ok(paths)
}

fn typo_warstwy(
    plan: &Dane,
    w: i64,
    h: i64,
    fps: i64,
    total: f64,
    out_dir: &Path,
    page: &mut Strona,
) -> Result<IndexMap<String, PathBuf>, BladSkryptu> {
    let mut out = IndexMap::new();
    if !plan.get("bloki").is_some_and(Dane::prawda) || typo_js().is_none() {
        return Ok(out);
    }
    let blank = edytor::blank_png(&zlacz(out_dir, "typo-pusty.png"), w, h)?;
    for warstwa in ["tyl", "przod"] {
        let ma = plan
            .get("bloki")
            .and_then(Dane::as_lista)
            .is_some_and(|bloki| bloki.iter().any(|b| edytor::typo_warstwy(b).contains(&warstwa)));
        if !ma {
            continue;
        }
        let arg = json!([
            {"typo": edytor::json_z_dane(plan)},
            w,
            h,
            fps,
            total,
            warstwa,
            true
        ]);
        let segs = page.evaluate(TYPO_KLATKI_JS, arg)?;
        let Some(arr) = segs.as_array() else {
            return Err(traceback("TypeError", "'NoneType' object is not iterable"));
        };
        let mut lista: Vec<(f64, Option<PathBuf>)> = Vec::new();
        for seg in arr {
            let Some(l) = seg.as_array() else { continue };
            if l.len() < 3 {
                continue;
            }
            let a_val = l[0]
                .as_i64()
                .or_else(|| l[0].as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64));
            let b_val = l[1]
                .as_i64()
                .or_else(|| l[1].as_f64().filter(|f| f.fract() == 0.0).map(|f| f as i64));
            let (Some(a), Some(b)) = (a_val, b_val) else {
                return Err(traceback(
                    "ValueError",
                    "Unknown format code 'd' for object of type 'float'",
                ));
            };
            let png = match &l[2] {
                Value::Null => None,
                Value::String(data) => Some(png_z_data_url(
                    data,
                    &zlacz(out_dir, &format!("typo-{warstwa}-{a:06}.png")),
                )?),
                _ => None,
            };
            lista.push(((b - a) as f64 / fps as f64, png));
        }
        let dest = zlacz(out_dir, &format!("typo-{warstwa}.ffconcat"));
        if let Some(d) = edytor::typo_concat(&lista, &blank, &dest)? {
            out.insert(warstwa.to_owned(), d);
        }
    }
    Ok(out)
}

fn kadr_osi(proj: &Dane, t: f64, w: i64, h: i64, dest: &Path) -> Result<PathBuf, BladSkryptu> {
    let lay = edytor::layout_clips(&lista_z(proj, "clips"));
    if lay.is_empty() {
        return Err(traceback("IndexError", "list index out of range"));
    }
    let (c, s, _e) = lay
        .iter()
        .find(|(_, s, e)| *s <= t && t < *e)
        .cloned()
        .unwrap_or_else(|| lay.last().cloned().unwrap_or_else(|| lay[0].clone()));
    let sp = predkosc_elementu(&c)?;
    let u = edytor::float_or(c.get("in"), 0.0) + (t - s) * sp;
    let fit = match c.get("fit").and_then(Dane::as_str) {
        Some("cover") => {
            let mut c2 = Dane::pusty();
            c2.set("zoom", Dane::Int(1));
            c2.set("fx", Dane::Float(0.5));
            c2.set("fy", Dane::Float(0.5));
            scal(&mut c2, &c);
            edytor::cover_filter(w, h, &c2)
        }
        Some("blur") => edytor::blur_filter(w, h, 0),
        _ => format!("scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black"),
    };
    let src_str = edytor::tekst_opcji(c.get("src"));
    let mut cmd: Vec<String> = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
    ];
    if c.get("kind").and_then(Dane::as_str) == Some("image") {
        cmd.push("-i".to_owned());
        cmd.push(src_str.clone());
    } else {
        cmd.push("-ss".to_owned());
        cmd.push(format!("{:.3}", 0.0f64.max(u)));
        cmd.push("-i".to_owned());
        cmd.push(src_str.clone());
    }
    let sdr = if c.get("kind").and_then(Dane::as_str) == Some("image") {
        String::new()
    } else {
        match util::probe_edytor(&sciezka(&src_str)).get("sdr") {
            Some(Dane::Str(s)) => s.clone(),
            _ => String::new(),
        }
    };
    let filtr = format!(
        "[0:v]{fit}{}",
        if sdr.is_empty() {
            String::new()
        } else {
            format!(",{sdr}")
        }
    );
    cmd.extend([
        "-frames:v".to_owned(),
        "1".to_owned(),
        "-filter_complex".to_owned(),
        filtr,
        edytor::tekst_sciezki(dest),
    ]);
    let r = uruchom_capture(&cmd)?;
    if proces::kod(r.status) != 0 {
        return Err(blad_wywolania(&cmd, proces::kod(r.status)));
    }
    Ok(dest.to_path_buf())
}

pub(crate) fn arkusz_typografii(
    proj: &Dane,
    plan: &Dane,
    chwile: &[f64],
    out: &Path,
    film: Option<&Path>,
    warianty: Option<&[(String, Dane)]>,
) -> Result<PathBuf, BladSkryptu> {
    let cv = proj.get("canvas").cloned().unwrap_or_else(Dane::pusty);
    let cw = edytor::float_or(cv.get("w"), 1920.0);
    let ch = edytor::float_or(cv.get("h"), 1080.0);
    let k = 1.0f64.min(720.0 / cw.max(ch));
    let w = even(cw * k);
    let h = even(ch * k);
    let idx = film.and_then(|f| edytor::maska_indeks(f, proj));
    let idx_ok = idx.as_ref().is_some_and(Dane::prawda);
    let warianty_sl: &[(String, Dane)] = warianty.unwrap_or(&[]);
    let kafle: Vec<(f64, Option<String>, Option<Dane>)> = if !warianty_sl.is_empty() {
        let t = *chwile
            .first()
            .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
        warianty_sl
            .iter()
            .map(|(podpis, q)| (t, Some(podpis.clone()), Some(q.clone())))
            .collect()
    } else {
        chwile.iter().map(|t| (*t, None, None)).collect()
    };
    let mut plany_dane: Vec<Dane> = Vec::new();
    for q in std::iter::once(plan).chain(warianty_sl.iter().map(|(_, q)| q)) {
        let mut p = Dane::pusty();
        p.set("typo", q.clone());
        plany_dane.push(p);
    }
    let tmp = utworz_tmp("typo-arkusz-", None)?;
    let mut page = strona(Some(plany_dane.as_slice()))?;
    let mut kadry: Vec<Value> = Vec::new();
    let mut obrazy: Vec<(f64, String, Option<String>)> = Vec::new();
    for (t, podpis, q) in kafle {
        let istnieje = obrazy.iter().find(|(x, _, _)| *x == t).cloned();
        let (src, maska) = if let Some((_, s, m)) = istnieje {
            (s, m)
        } else {
            let f = kadr_osi(proj, t, w, h, &zlacz(&tmp.0, &format!("k{}.png", obrazy.len())))?;
            let m = if idx_ok {
                film.map(|film| {
                    let fps = edytor::float_or(cv.get("fps"), 30.0);
                    let nr = (t * fps + 1e-6) as i64;
                    zlacz(&edytor::maska_dir(film), &format!("k{nr:06}.png"))
                })
            } else {
                None
            };
            let fdane = fs::read(&f).map_err(|e| BladSkryptu::from(Blad::systemu(e, &f)))?;
            let src = format!("data:image/png;base64,{}", edytor::base64(&fdane));
            let maska = match m {
                Some(mp) if mp.is_file() => {
                    let mdane = fs::read(&mp).map_err(|e| BladSkryptu::from(Blad::systemu(e, &mp)))?;
                    Some(format!("data:image/png;base64,{}", edytor::base64(&mdane)))
                }
                _ => None,
            };
            obrazy.push((t, src.clone(), maska.clone()));
            (src, maska)
        };
        kadry.push(Value::Array(vec![
            Value::String(src),
            json!(t),
            maska.map(Value::String).unwrap_or(Value::Null),
            q.map(|d| edytor::json_z_dane(&d)).unwrap_or(Value::Null),
            podpis.map(Value::String).unwrap_or(Value::Null),
        ]));
    }
    let arg = Value::Array(vec![
        json!({"typo": edytor::json_z_dane(plan)}),
        json!(w),
        json!(h),
        Value::Array(kadry),
        json!(if h > w { 4 } else { 3 }),
    ]);
    let data = page.evaluate(ARKUSZ_JS, arg)?;
    page.zamknij();
    let Some(data_str) = data.as_str() else {
        return Err(traceback(
            "AttributeError",
            "'NoneType' object has no attribute 'split'",
        ));
    };
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| BladSkryptu::from(Blad::systemu(e, parent)))?;
    }
    png_z_data_url(data_str, out)?;
    Ok(out.to_path_buf())
}

fn karta_vaapi() -> Option<String> {
    let ffmpeg = wideo_lib::need("ffmpeg").ok()?;
    for karta in edytor::karty_vaapi() {
        let mut args: Vec<String> = vec![
            ffmpeg.clone(),
            "-nostdin".to_owned(),
            "-hide_banner".to_owned(),
            "-loglevel".to_owned(),
            "error".to_owned(),
            "-vaapi_device".to_owned(),
            karta.clone(),
            "-f".to_owned(),
            "lavfi".to_owned(),
            "-i".to_owned(),
            "color=c=black:s=64x64:r=30:d=0.1".to_owned(),
            "-vf".to_owned(),
            edytor::VAAPI_KONIEC.to_owned(),
        ];
        args.extend(edytor::_vaapi_wyjscie(18, "medium", true, Some((1080, 1920))));
        args.extend(["-f".to_owned(), "null".to_owned(), "-".to_owned()]);
        let Ok(mut dziecko) = Command::new(args[0].as_str())
            .args(&args[1..])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        let start = Instant::now();
        let ok = loop {
            match dziecko.try_wait() {
                Ok(Some(status)) => break status.success(),
                Ok(None) if start.elapsed() < Duration::from_secs(30) => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                _ => {
                    let _ = dziecko.kill();
                    let _ = dziecko.wait();
                    break false;
                }
            }
        };
        if ok {
            return Some(karta);
        }
    }
    None
}

fn koder_wideo_render(w: i64, h: i64) -> Result<edytor::Koder, BladSkryptu> {
    let tryb = edytor::tryb_kodera();
    let karta = if tryb == "auto" {
        karta_vaapi()
    } else if tryb == "vaapi" {
        Some(
            edytor::karty_vaapi()
                .into_iter()
                .next()
                .unwrap_or_else(|| edytor::KARTA_DOMYSLNA.to_owned()),
        )
    } else {
        None
    };
    let enc = edytor::enc_limits();
    edytor::koder_wideo_z(20, "veryfast", false, Some((w, h)), &tryb, karta.as_deref(), &enc).map_err(BladSkryptu::from)
}

pub(crate) fn cmd_render(film: &Path, out_arg: Option<&str>) -> Result<i32, BladSkryptu> {
    let proj = load(film)?;
    let texts: Vec<Dane> = lista_z(&proj, "texts")
        .into_iter()
        .filter(|x| {
            let t = match x.get("text") {
                Some(v) if v.prawda() => v.tekst(),
                _ => String::new(),
            };
            !system::py_strip(&t).is_empty()
        })
        .collect();
    let mut wej = proj.clone();
    wej.set("texts", Dane::List(texts.clone()));
    let p = match edytor::normalize(&wej, &mut |s: &str| resolve(s)) {
        Ok(p) => p,
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Projekt,
            tekst,
        }) => {
            return Err(BladSkryptu::SystemExit(format!(
                "projekt nie przechodzi walidacji: {tekst}"
            )));
        }
        Err(e) => return Err(e.into()),
    };
    let mut kept: Vec<Dane> = Vec::new();
    for x in lista_z(&p, "texts") {
        let i = edytor::int_or(x.get("i"), -1);
        let Some(t) = (i >= 0).then(|| texts.get(i as usize)).flatten() else {
            return Err(traceback("IndexError", "list index out of range"));
        };
        kept.push(t.clone());
    }
    let out = match out_arg.filter(|s| !s.is_empty()) {
        Some(o) => sciezka(o),
        None => edytor::export_name(film)?,
    };
    let mut info_src: IndexMap<String, Dane> = IndexMap::new();
    for c in lista_z(&p, "clips") {
        if c.get("kind").and_then(Dane::as_str) == Some("video") {
            let src = edytor::tekst_opcji(c.get("src"));
            info_src.insert(src.clone(), util::probe_edytor(&sciezka(&src)));
        }
    }
    let mut has_audio: HashMap<String, bool> = HashMap::new();
    let mut sdr: HashMap<String, String> = HashMap::new();
    for (k, v) in &info_src {
        has_audio.insert(k.clone(), v.get("audio").is_some_and(Dane::prawda));
        sdr.insert(k.clone(), v.get("sdr").and_then(Dane::as_str).unwrap_or("").to_owned());
    }
    for (k, v) in &info_src {
        if let Some(hdr) = v.get("hdr").filter(|x| x.prawda()) {
            println!(
                "  HDR ({}): {} przeliczam na zwykły obraz (SDR)",
                hdr.tekst(),
                edytor::nazwa_sciezki(&sciezka(k))
            );
        }
    }
    let canvas = p.get("canvas").cloned().unwrap_or_else(Dane::pusty);
    let w = edytor::int_or(canvas.get("w"), 1920);
    let h = edytor::int_or(canvas.get("h"), 1080);
    let fps = edytor::int_or(canvas.get("fps"), 30);
    let duration = edytor::float_or(p.get("duration"), 0.0);
    let typo_plan = p.get("typo").cloned().unwrap_or_else(Dane::pusty);
    let ma_typo_bloki = typo_plan.get("bloki").is_some_and(Dane::prawda);
    let mut jobs: Vec<(Dane, i64)> = kept.iter().map(|t| (t.clone(), -1)).collect();
    for x in lista_z(&p, "texts") {
        if x.get("kara").is_some_and(Dane::prawda) {
            let i = edytor::int_or(x.get("i"), 0);
            let words_len = texts
                .get(i as usize)
                .and_then(|t| t.get("words"))
                .and_then(Dane::as_lista)
                .map(|l| l.len())
                .unwrap_or(0);
            let Some(t) = texts.get(i as usize) else { continue };
            for j in 0..words_len {
                jobs.push((t.clone(), j as i64));
            }
        }
    }
    let wynik = wideo_lib::z_miejscem_renderu(
        "jarvo skrypt projekt render",
        2.0,
        || -> Result<(i32, Option<String>, f64), BladSkryptu> {
            let baza = wideo_lib::baza_robocza()?;
            let tmp = utworz_tmp("projekt-", baza.as_deref())?;
            let tmp_path = tmp.0.clone();
            let mut allp: Vec<PathBuf> = Vec::new();
            let mut typo: IndexMap<String, PathBuf> = IndexMap::new();
            if !jobs.is_empty() || ma_typo_bloki {
                let mut plan = Dane::pusty();
                plan.set("texts", Dane::List(jobs.iter().map(|(t, _)| t.clone()).collect()));
                plan.set("typo", typo_plan.clone());
                let plany = vec![plan];
                let mut page = strona(Some(plany.as_slice()))?;
                let texts_do: Vec<Dane> = jobs.iter().map(|(t, _)| t.clone()).collect();
                let hi: Vec<i64> = jobs.iter().map(|(_, j)| *j).collect();
                allp = text_pngs(&texts_do, w, h, &tmp_path, Some(hi.as_slice()), Some(&mut page))?;
                typo = typo_warstwy(&typo_plan, w, h, fps, duration, &tmp_path, &mut page)?;
                page.zamknij();
            }
            let pngs: Vec<PathBuf> = allp.iter().take(kept.len()).cloned().collect();
            let mut rest = allp.iter().skip(kept.len()).cloned();
            let mut kara: HashMap<i64, Vec<PathBuf>> = HashMap::new();
            for x in lista_z(&p, "texts") {
                if x.get("kara").is_some_and(Dane::prawda) {
                    let i = edytor::int_or(x.get("i"), 0);
                    let words_len = texts
                        .get(i as usize)
                        .and_then(|t| t.get("words"))
                        .and_then(Dane::as_lista)
                        .map(|l| l.len())
                        .unwrap_or(0);
                    let mut lista = Vec::new();
                    for _ in 0..words_len {
                        let png = rest.next().ok_or_else(|| traceback("StopIteration", ""))?;
                        lista.push(png);
                    }
                    kara.insert(i, lista);
                }
            }
            let layer = if kara.is_empty() {
                None
            } else {
                let blank = edytor::blank_png(&zlacz(&tmp_path, "pusty.png"), w, h)?;
                edytor::karaoke_concat(&p, &kara, &blank, &zlacz(&tmp_path, "karaoke.ffconcat"))?
            };
            let maska = if typo.contains_key("tyl") {
                edytor::maska_concat(film, &proj, &p, &tmp_path)?
            } else {
                None
            };
            let mut szum_map: HashMap<String, f64> = HashMap::new();
            let szum_zakresy = edytor::szum_zakresy(&p);
            if let Some(m) = szum_zakresy.jako_dict() {
                for (s, v) in m {
                    let l = v.jako_lista();
                    let od = edytor::float_or(l.and_then(|l| l.first()), 0.0);
                    let dl = edytor::float_or(l.and_then(|l| l.get(1)), 0.0);
                    let cmd = edytor::szum_cmd(Path::new(s), &ffmpeg_bin(), od, dl);
                    let r = uruchom_capture(&cmd)?;
                    let wynik_szum = if proces::kod(r.status) == 0 {
                        edytor::szum_z_logu(&String::from_utf8_lossy(&r.stderr))
                    } else {
                        None
                    };
                    if let Some(wynik_szum) = wynik_szum {
                        szum_map.insert(s.clone(), wynik_szum);
                    }
                    println!(
                        "  czysty głos: {}, tło {} dB",
                        edytor::nazwa_sciezki(&sciezka(s)),
                        match wynik_szum {
                            Some(x) => format!("{x:.0}"),
                            None => "?".to_owned(),
                        }
                    );
                }
            }
            let mut typo_dane = Dane::pusty();
            for (k, v) in &typo {
                typo_dane.set(k, Dane::Str(edytor::tekst_sciezki(v)));
            }
            let kod = koder_wideo_render(w, h)?;
            let opcje = OpcjeBuild {
                ffmpeg: "ffmpeg",
                karaoke: layer.as_deref(),
                typo: Some(&typo_dane),
                maska: maska.as_deref(),
                sdr: Some(&sdr),
                szum: Some(&szum_map),
            };
            let ctx = util::kontekst_edytora();
            let cmd = edytor::build_command(&p, &has_audio, &pngs, &out, &opcje, &kod, &ctx)?;
            let t0 = edytor::czas_teraz();
            let r = uruchom_capture(&cmd)?;
            let czas = edytor::czas_teraz() - t0;
            let kod_wyjscia = proces::kod(r.status);
            if kod_wyjscia != 0 {
                let stderr = String::from_utf8_lossy(&r.stderr);
                return Ok((1, Some(ogon_znakow(system::py_strip(&stderr), 1500)), czas));
            }
            Ok((0, None, czas))
        },
    )?;
    let (kod, blad, czas) = wynik;
    if kod != 0 {
        eprintln!("{}", blad.unwrap_or_default());
        return Ok(1);
    }
    let info = util::probe_edytor(&out);
    println!(
        "Gotowe w {czas:.1} s: {} · {}×{} · {:.2} s",
        edytor::tekst_sciezki(&out),
        edytor::tekst_opcji(info.get("w")),
        edytor::tekst_opcji(info.get("h")),
        edytor::float_or(info.get("duration"), 0.0)
    );
    let otwarte: Vec<String> = lista_z(&proj, "notes")
        .iter()
        .filter(|n| n.jako_dict().is_some() && !n.get("done").is_some_and(Dane::prawda))
        .map(|n| n.get("id").map(Dane::tekst).unwrap_or_else(|| "None".to_owned()))
        .collect();
    if !otwarte.is_empty() {
        println!(
            "⚠ otwarte uwagi właściciela: {} (zamknij: jarvo skrypt projekt uwaga <film> <id> --zrobione|--odrzuc)",
            otwarte.join(", ")
        );
    }
    if lista_z(&p, "clips").len() > 1 {
        println!(
            "Cięcia sprawdzisz obrazem: jarvo skrypt krytyka ciecia {} --projekt {}",
            edytor::tekst_sciezki(&out),
            edytor::tekst_sciezki(film)
        );
    }
    println!("MEDIA:{}", edytor::tekst_sciezki(&out));
    Ok(0)
}

// ------------------------------------------------------------------ film z kodu → projekt edytora

fn sciezki_dir(film: &Path) -> PathBuf {
    edytor::z_nazwa(film, &format!("{}-sciezki", edytor::rdzen_sciezki(film)))
}

fn kanon(x: &Dane) -> Dane {
    match x {
        Dane::Bool(_) | Dane::Null | Dane::Str(_) | Dane::Path(_) => x.clone(),
        Dane::Int(i) => Dane::Float(edytor::zaokraglij(*i as f64, 4)),
        Dane::Float(f) => Dane::Float(edytor::zaokraglij(*f, 4)),
        Dane::List(v) => Dane::List(v.iter().map(kanon).collect()),
        Dane::Tuple(v) => Dane::Tuple(v.clone()),
        Dane::Dict(m) => {
            let mut out = IndexMap::new();
            for (k, v) in m {
                out.insert(k.clone(), kanon(v));
            }
            Dane::Dict(out)
        }
    }
}

pub(crate) fn podpis(proj: &Dane, kanoniczny: bool) -> String {
    let mut tresc = Dane::pusty();
    for k in ["canvas", "clips", "texts", "audio"] {
        let v = proj.get(k).cloned().unwrap_or(Dane::Null);
        tresc.set(k, if kanoniczny { kanon(&v) } else { v });
    }
    let tekst = edytor::json_dumps(&tresc, None, true);
    let hash = edytor::sha1_hex(tekst.as_bytes());
    hash.chars().take(16).collect()
}

fn ciecia_z(spec: Option<&str>, dur: f64) -> Result<Vec<f64>, BladSkryptu> {
    let Some(spec) = spec.filter(|s| !s.is_empty()) else {
        return Ok(Vec::new());
    };
    let p = sciezka(spec);
    let mut t: Vec<f64> = Vec::new();
    if p.is_file() {
        let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?;
        let d = parsuj_json(&tekst)?;
        if let Value::Object(m) = &d
            && let Some(Value::Array(uj)) = m.get("ujecia")
        {
            for u in uj.iter().skip(1) {
                if let Value::Object(um) = u
                    && let Some(start) = um.get("start")
                {
                    t.push(wartosc_f64(start)?);
                }
            }
        } else {
            let xs: Option<&Vec<Value>> = match &d {
                Value::Object(m) => m.get("ev").and_then(Value::as_array),
                Value::Array(a) => Some(a),
                _ => None,
            };
            if let Some(xs) = xs {
                for x in xs {
                    match x {
                        Value::Number(_) | Value::Bool(_) => t.push(wartosc_f64(x)?),
                        Value::Object(m)
                            if m.get("type").and_then(Value::as_str) == Some("cut") && m.contains_key("t") =>
                        {
                            t.push(wartosc_f64(m.get("t").unwrap_or(&Value::Null))?);
                        }
                        _ => {}
                    }
                }
            }
        }
    } else {
        let spec_zam = spec.replace(';', ",");
        for x in spec_zam.split(',') {
            if x.trim().is_empty() {
                continue;
            }
            match x.trim().parse::<f64>() {
                Ok(v) => t.push(v),
                Err(_) => {
                    return Err(BladSkryptu::SystemExit(format!(
                        "--ciecia: liczby po przecinku albo plik JSON, nie {}",
                        system::repr_napisu(spec)
                    )));
                }
            }
        }
    }
    let mut out: Vec<f64> = t
        .into_iter()
        .filter(|x| MIN_CZESC <= *x && *x <= dur - MIN_CZESC)
        .map(|x| edytor::zaokraglij(x, 3))
        .collect();
    out.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    out.dedup_by(|a, b| *a == *b);
    Ok(out)
}

fn slowa_z_pliku(path: &Path) -> Result<Vec<Vec<Dane>>, BladSkryptu> {
    let tekst = przenosne::czytaj_tekst(path, Kodowanie::Utf8, 10)?;
    let d = parsuj_json(&tekst)?;
    let xs: Option<&Vec<Value>> = match &d {
        Value::Object(m) => m.get("words").and_then(Value::as_array),
        Value::Array(a) => Some(a),
        _ => None,
    };
    let mut out: Vec<Vec<Dane>> = Vec::new();
    if let Some(xs) = xs {
        for w in xs {
            match w {
                Value::Object(m) => {
                    let text_val = m.get("text").filter(|v| prawdziwa(v)).cloned();
                    let word_val = m.get("word").filter(|v| prawdziwa(v)).cloned();
                    let tekst_w = text_val.or(word_val).map(|v| value_tekst(&v)).unwrap_or_default();
                    let tekst_w = system::py_strip(&tekst_w).to_owned();
                    if !tekst_w.is_empty() {
                        let start = m.get("start").ok_or_else(|| traceback("KeyError", "'start'"))?;
                        let end = m.get("end").ok_or_else(|| traceback("KeyError", "'end'"))?;
                        out.push(vec![
                            Dane::Float(wartosc_f64(start)?),
                            Dane::Float(wartosc_f64(end)?),
                            Dane::Str(tekst_w),
                            Dane::Bool(m.get("podzial").is_some_and(prawdziwa)),
                        ]);
                    }
                }
                Value::Array(l) if l.len() >= 3 => {
                    let t2 = value_tekst(&l[2]);
                    let t2 = system::py_strip(&t2).to_owned();
                    if !t2.is_empty() {
                        out.push(vec![
                            Dane::Float(wartosc_f64(&l[0])?),
                            Dane::Float(wartosc_f64(&l[1])?),
                            Dane::Str(t2),
                            Dane::Bool(false),
                        ]);
                    }
                }
                _ => {}
            }
        }
    }
    if out.is_empty() {
        return Err(BladSkryptu::SystemExit(format!(
            "{}: brak słów z czasem",
            edytor::tekst_sciezki(path)
        )));
    }
    out.sort_by(|a, b| {
        let ta = edytor::float_or(a.first(), 0.0);
        let tb = edytor::float_or(b.first(), 0.0);
        ta.partial_cmp(&tb).unwrap_or(std::cmp::Ordering::Equal)
    });
    Ok(out)
}

fn linie_napisow(
    srt: Option<&Path>,
    slowa: Option<&[Vec<Dane>]>,
    pion_: bool,
    karaoke: bool,
    fps: f64,
    ciecia: &[f64],
) -> Result<Vec<Dane>, BladSkryptu> {
    if let Some(srt_path) = srt {
        let tekst = czytaj_lossy(srt_path)?;
        let mut lines: Vec<Dane> = edytor::parse_srt(&tekst, 5000)
            .into_iter()
            .map(|k| {
                let start = k.get("start").cloned().unwrap_or(Dane::Float(0.0));
                let end = k.get("end").cloned().unwrap_or(Dane::Float(0.0));
                let txt = edytor::tekst_opcji(k.get("text"))
                    .split_whitespace()
                    .collect::<Vec<_>>()
                    .join(" ");
                Dane::slownik([("start", start), ("end", end), ("text", Dane::Str(txt))])
            })
            .collect();
        if let Some(slowa) = slowa {
            for ln in &mut lines {
                let start = edytor::float_or(ln.get("start"), 0.0);
                let end = edytor::float_or(ln.get("end"), 0.0);
                let ws: Vec<&Vec<Dane>> = slowa
                    .iter()
                    .filter(|w| {
                        let w0 = edytor::float_or(w.first(), 0.0);
                        let w1 = edytor::float_or(w.get(1), 0.0);
                        let mid = (w0 + w1) / 2.0;
                        start - 0.05 <= mid && mid <= end + 0.05
                    })
                    .collect();
                let tekst_ln = edytor::tekst_opcji(ln.get("text"));
                let tokens: Vec<&str> = tekst_ln.split_whitespace().collect();
                if !ws.is_empty() && ws.len() == tokens.len() {
                    let mut words = Vec::new();
                    for (w, t) in ws.iter().zip(tokens.iter()) {
                        let w0 = edytor::float_or(w.first(), 0.0);
                        let w1 = edytor::float_or(w.get(1), 0.0);
                        words.push(Dane::List(vec![
                            Dane::Float(edytor::zaokraglij(0.0f64.max(w0 - start), 3)),
                            Dane::Float(edytor::zaokraglij(0.0f64.max(w1 - start), 3)),
                            Dane::Str((*t).to_owned()),
                        ]));
                    }
                    ln.set("words", Dane::List(words));
                }
            }
        }
        return Ok(lines);
    }
    let words_dane: Vec<Dane> = slowa.unwrap_or(&[]).iter().map(|w| Dane::List(w.clone())).collect();
    let zasady = ZasadyNapisy {
        max_chars: if pion_ {
            edytor::NAPIS_ZNAKI_PION
        } else {
            edytor::NAPIS_ZNAKI
        },
        max_lines: if karaoke { 1 } else { 2 },
        fps,
        ciecia: ciecia.to_vec(),
        ..Default::default()
    };
    Ok(edytor::lines_from_words(&words_dane, &zasady))
}

fn ebur(args: &[String]) -> Result<(Option<f64>, Option<f64>), BladSkryptu> {
    let r = uruchom_capture(args)?;
    let stderr = String::from_utf8_lossy(&r.stderr);
    let s = stderr.rsplit("Summary:").next().unwrap_or(&stderr);
    let lufs = if proces::kod(r.status) == 0 {
        RE_EBUR_I
            .captures(s)
            .and_then(|c| c.get(1))
            .and_then(|m| m.as_str().parse::<f64>().ok())
    } else {
        None
    };
    let peak = RE_EBUR_PK.captures(s).and_then(|c| {
        let g = c.get(1)?.as_str();
        if g == "-inf" { None } else { g.parse::<f64>().ok() }
    });
    Ok((lufs, peak))
}

fn kopia_dzwieku(src: &Path, dest: &Path, dl: Option<f64>, wzmocnienie: f64) -> Result<f64, BladSkryptu> {
    let ff = ffmpeg_bin();
    let mut args: Vec<String> = vec![
        ff.clone(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-nostats".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(src),
        "-map".to_owned(),
        "0:a:0".to_owned(),
    ];
    if let Some(d) = dl.filter(|d| *d != 0.0) {
        args.push("-t".to_owned());
        args.push(edytor::f_liczba(d));
    }
    args.extend([
        "-af".to_owned(),
        "ebur128=peak=sample".to_owned(),
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ]);
    let (_, szczyt) = ebur(&args)?;
    let k = match szczyt {
        Some(s) => wzmocnienie.min(10f64.powf((-0.1 - s) / 20.0)),
        None => wzmocnienie,
    };
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| BladSkryptu::from(Blad::systemu(e, parent)))?;
    }
    let mut cmd: Vec<String> = vec![
        ff,
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(src),
        "-map".to_owned(),
        "0:a:0".to_owned(),
    ];
    if let Some(d) = dl.filter(|d| *d != 0.0) {
        cmd.push("-t".to_owned());
        cmd.push(edytor::f_liczba(d));
    }
    if (k - 1.0).abs() > 1e-4 {
        cmd.push("-af".to_owned());
        cmd.push(format!("volume={k:.6}"));
    }
    cmd.extend([
        "-ar".to_owned(),
        "48000".to_owned(),
        "-ac".to_owned(),
        "2".to_owned(),
        "-c:a".to_owned(),
        "pcm_s16le".to_owned(),
        edytor::tekst_sciezki(dest),
    ]);
    let r = uruchom_capture(&cmd)?;
    if proces::kod(r.status) != 0 {
        let stderr = String::from_utf8_lossy(&r.stderr);
        return Err(BladSkryptu::SystemExit(format!(
            "nie umiem skopiować dźwięku {}: {}",
            edytor::tekst_sciezki(src),
            ogon_znakow(system::py_strip(&stderr), 300)
        )));
    }
    Ok(wzmocnienie / k)
}

fn glosnosc_sumy(audio: &[Dane], dur: f64) -> Result<Option<f64>, BladSkryptu> {
    let ff = ffmpeg_bin();
    let mut args: Vec<String> = vec![
        ff,
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-nostats".to_owned(),
    ];
    let mut graph: Vec<String> = Vec::new();
    let mut mix = String::new();
    for (k, m) in audio.iter().enumerate() {
        let in_c = edytor::float_or(m.get("in"), 0.0);
        let out_c = edytor::float_or(m.get("out"), 0.0);
        args.extend([
            "-ss".to_owned(),
            edytor::f_liczba(in_c),
            "-t".to_owned(),
            edytor::f_liczba(out_c - in_c),
            "-i".to_owned(),
            edytor::tekst_opcji(m.get("src")),
        ]);
        let ms = edytor::zaokraglij_do_int(edytor::float_or(m.get("start"), 0.0) * 1000.0);
        graph.push(format!(
            "[{k}:a]volume={},aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,adelay={ms}|{ms}[m{k}]",
            edytor::f_liczba(edytor::float_or(m.get("volume"), 1.0))
        ));
        mix.push_str(&format!("[m{k}]"));
    }
    graph.push(format!(
        "{mix}amix=inputs={}:duration=longest:normalize=0,apad=whole_dur={},atrim=end={},ebur128=peak=sample[o]",
        audio.len(),
        edytor::f_liczba(dur),
        edytor::f_liczba(dur)
    ));
    args.extend([
        "-filter_complex".to_owned(),
        graph.join(";"),
        "-map".to_owned(),
        "[o]".to_owned(),
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ]);
    Ok(ebur(&args)?.0)
}

fn plik_od(spec: &str) -> Result<(PathBuf, f64), BladSkryptu> {
    let mut plik = spec.to_owned();
    let mut od = 0.0f64;
    if spec.contains('@') {
        let (a, b) = spec.rsplit_once('@').unwrap_or((spec, ""));
        if let Ok(v) = b.trim().parse::<f64>() {
            plik = a.to_owned();
            od = v;
        }
    }
    let p = edytor::resolve_sciezki(&sciezka(&plik));
    if !p.is_file() || !matches!(edytor::media_kind(&p), Some("audio") | Some("video")) {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma pliku dźwięku: {}",
            edytor::tekst_sciezki(&p)
        )));
    }
    Ok((p, 0.0f64.max(od)))
}

fn edytowany(film: &Path) -> Result<bool, BladSkryptu> {
    let pp = edytor::project_path(film);
    if !pp.is_file() {
        return Ok(false);
    }
    let tekst = match przenosne::czytaj_tekst(&pp, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(_) => return Ok(true),
    };
    let proj = match parsuj_json(&tekst) {
        Ok(v) => edytor::dane_z_json(&v),
        Err(_) => return Ok(true),
    };
    let zk = proj
        .get("zKodu")
        .filter(|x| x.prawda())
        .or_else(|| proj.get("clipmaker").filter(|x| x.prawda()));
    let Some(zk) = zk else {
        return Ok(true);
    };
    let pod = podpis(&proj, true);
    let rozny = match zk.get("podpis") {
        Some(Dane::Str(s)) => s != &pod,
        Some(Dane::Null) | None => true,
        Some(_) => true,
    };
    Ok(rozny)
}

fn od_spec(spec: &str) -> (String, Option<f64>) {
    if spec.contains('@') {
        let (x, y) = spec.rsplit_once('@').unwrap_or((spec, ""));
        if let Ok(v) = y.trim().parse::<f64>() {
            return (x.to_owned(), Some(0.0f64.max(v)));
        }
    }
    (spec.to_owned(), None)
}

fn z_planu_muzyki(path: &Path) -> Result<(IndexMap<String, String>, Option<f64>), BladSkryptu> {
    let tekst = match przenosne::czytaj_tekst(path, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(e) => {
            return Err(BladSkryptu::SystemExit(format!(
                "--z-muzyki: nie umiem odczytać {}: {e}",
                edytor::tekst_sciezki(path)
            )));
        }
    };
    let jv = match parsuj_json(&tekst) {
        Ok(v) => v,
        Err(e) => {
            return Err(BladSkryptu::SystemExit(format!(
                "--z-muzyki: nie umiem odczytać {}: {e}",
                edytor::tekst_sciezki(path)
            )));
        }
    };
    let j = edytor::dane_z_json(&jv);
    let mut sc: IndexMap<String, String> = IndexMap::new();
    if let Some(m) = j.get("sciezki").and_then(Dane::as_dict) {
        for (k, v) in m {
            if NAZWY_SCIEZEK.iter().any(|(n, _)| *n == k.as_str()) && v.prawda() {
                let v_s = v.tekst();
                let p = if Path::new(&v_s).is_absolute() {
                    system::pathlib(OsStr::new(&v_s))
                } else {
                    zlacz(&edytor::rodzic_sciezki(path), &v_s)
                };
                sc.insert(k.clone(), edytor::tekst_sciezki(&p));
            }
        }
    }
    if sc.is_empty() {
        return Err(BladSkryptu::SystemExit(format!(
            "--z-muzyki: {} nie ma ścieżek (zrób muzykę od nowa: jarvo skrypt muzyka zrob zapisuje je sama)",
            edytor::nazwa_sciezki(path)
        )));
    }
    let od = j
        .get("lektor")
        .and_then(Dane::as_dict)
        .and_then(|m| m.get("od"))
        .filter(|v| !matches!(v, Dane::Null));
    let od_val = match od {
        Some(v) if sc.contains_key("glos") => Some(edytor::float_z_dane(v)?),
        _ => None,
    };
    Ok((sc, od_val))
}

fn pl_ascii_lower(s: &str) -> String {
    s.to_lowercase()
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
            _ => c,
        })
        .collect()
}

fn projekt_z_kodu(film: &Path, pola: &Map<String, Value>, argv: &[String]) -> Result<Dane, BladSkryptu> {
    let obraz_str = arg_tekst_wymagany(pola, "obraz")?;
    let obraz = edytor::resolve_sciezki(&sciezka(&obraz_str));
    let info = util::probe_edytor(&obraz);
    if !info.get("ok").is_some_and(Dane::prawda) || !info.get("duration").is_some_and(Dane::prawda) {
        return Err(BladSkryptu::SystemExit(format!(
            "nie mogę odczytać obrazu: {}",
            edytor::tekst_sciezki(&obraz)
        )));
    }
    let dur = edytor::float_z_dane(info.get("duration").unwrap_or(&Dane::Null))?;
    let kat = sciezki_dir(film);
    fs::create_dir_all(&kat).map_err(|e| BladSkryptu::from(Blad::systemu(e, &kat)))?;
    let ff = ffmpeg_bin();
    let cel = zlacz(&kat, &format!("obraz{}", edytor::sufiks_sciezki(&obraz).to_lowercase()));
    if obraz != cel {
        let mut cmd: Vec<String> = vec![
            ff,
            "-nostdin".to_owned(),
            "-hide_banner".to_owned(),
            "-loglevel".to_owned(),
            "error".to_owned(),
            "-y".to_owned(),
            "-i".to_owned(),
            edytor::tekst_sciezki(&obraz),
            "-map".to_owned(),
            "0:v:0".to_owned(),
            "-c:v".to_owned(),
            "copy".to_owned(),
            "-an".to_owned(),
        ];
        let suf = edytor::sufiks_sciezki(&cel).to_lowercase();
        if matches!(suf.as_str(), ".mp4" | ".mov" | ".m4v") {
            cmd.extend(["-movflags".to_owned(), "+faststart".to_owned()]);
        }
        cmd.push(edytor::tekst_sciezki(&cel));
        let r = uruchom_capture(&cmd)?;
        if proces::kod(r.status) != 0 {
            let stderr = String::from_utf8_lossy(&r.stderr);
            return Err(BladSkryptu::SystemExit(format!(
                "nie umiem skopiować obrazu: {}",
                ogon_znakow(system::py_strip(&stderr), 300)
            )));
        }
    }
    let w_in = match info.get("w") {
        Some(v) if v.prawda() => edytor::float_or(Some(v), 1920.0),
        _ => 1920.0,
    };
    let h_in = match info.get("h") {
        Some(v) if v.prawda() => edytor::float_or(Some(v), 1080.0),
        _ => 1080.0,
    };
    let (w, h) = edytor::kadr_eksportu(even(w_in), even(h_in));
    let fps_in = match info.get("fps") {
        Some(v) if v.prawda() => edytor::float_or(Some(v), 30.0),
        _ => 30.0,
    };
    let mut best = FPS[0];
    let mut best_d = (best as f64 - fps_in).abs();
    for &f in FPS.iter().skip(1) {
        let d = (f as f64 - fps_in).abs();
        if d < best_d {
            best = f;
            best_d = d;
        }
    }
    let mut proj = Dane::slownik([
        ("version", Dane::Int(1)),
        ("format", Dane::Str("orig".to_owned())),
        (
            "canvas",
            Dane::slownik([("w", Dane::Int(w)), ("h", Dane::Int(h)), ("fps", Dane::Int(best))]),
        ),
        ("clips", Dane::List(Vec::new())),
        ("texts", Dane::List(Vec::new())),
        ("audio", Dane::List(Vec::new())),
    ]);
    let ciecia = ciecia_z(arg_tekst(pola, "ciecia").as_deref(), dur)?;
    let mut granice: Vec<f64> = vec![0.0];
    granice.extend(ciecia.iter().copied());
    granice.push(dur);
    {
        let clips = lista_mut(&mut proj, "clips")?;
        for para in granice.windows(2) {
            clips.push(Dane::slownik([
                ("id", Dane::Str(new_id("c"))),
                ("src", Dane::Str(edytor::tekst_sciezki(&cel))),
                ("kind", Dane::Str("video".to_owned())),
                ("in", Dane::Float(edytor::zaokraglij(para[0], 3))),
                ("out", Dane::Float(edytor::zaokraglij(para[1], 3))),
                ("speed", Dane::Int(1)),
                ("volume", Dane::Int(1)),
                ("muted", Dane::Bool(false)),
                ("fit", Dane::Str("contain".to_owned())),
            ]));
        }
    }
    let mut zrodla = Dane::pusty();
    zrodla.set("obraz", Dane::Str(edytor::tekst_sciezki(&obraz)));
    let mut specs: IndexMap<String, Option<String>> = IndexMap::new();
    for (rola, _) in NAZWY_SCIEZEK {
        specs.insert(rola.to_owned(), arg_tekst(pola, rola));
    }
    let glos_arg = arg_tekst(pola, "glos").filter(|s| !s.is_empty());
    let mut glos_od = glos_arg.as_deref().and_then(|g| od_spec(g).1);
    if let Some(zm) = arg_tekst(pola, "z_muzyki").filter(|s| !s.is_empty()) {
        let zm_res = edytor::resolve_sciezki(&sciezka(&zm));
        let (z_muzyki, lektor_od) = z_planu_muzyki(&zm_res)?;
        let ma_glos = z_muzyki.contains_key("glos");
        for (rola, plik) in z_muzyki {
            let puste = specs
                .get(&rola)
                .is_none_or(|x| x.as_deref().is_none_or(|s| s.is_empty()));
            if puste {
                specs.insert(rola.clone(), Some(plik));
                if rola == "glos" {
                    glos_od = lektor_od;
                }
            }
        }
        zrodla.set("muzyka_plan", Dane::Str(edytor::tekst_sciezki(&zm_res)));
        if ma_glos {
            let mut sc = Dane::pusty();
            sc.set("wlacz", Dane::Bool(false));
            proj.set("sciszanie", sc);
        }
    }
    let mut sciezki: Vec<(String, String, bool, String)> = Vec::new();
    for (rola, _nazwa) in NAZWY_SCIEZEK {
        if let Some(spec) = specs.get(rola).and_then(|s| s.as_deref()).filter(|s| !s.is_empty()) {
            let nazwa = NAZWY_SCIEZEK
                .iter()
                .find_map(|(k, n)| (*k == rola).then_some(*n))
                .unwrap_or(rola);
            sciezki.push((rola.to_owned(), spec.to_owned(), rola != "muzyka", nazwa.to_owned()));
        }
    }
    if let Some(audio_arr) = pola.get("audio").and_then(Value::as_array) {
        for spec in audio_arr {
            let Some(spec) = spec.as_str() else { continue };
            let (nazwa, plik) = match spec.split_once('=') {
                Some((a, b)) => (a, b),
                None => ("", ""),
            };
            if plik.is_empty() {
                return Err(BladSkryptu::SystemExit(format!(
                    "--audio: NAZWA=plik[@od], nie {}",
                    system::repr_napisu(spec)
                )));
            }
            let nazwa_ascii = pl_ascii_lower(nazwa.trim());
            let plik_nazwa = RE_NIE_ALNUM.replace_all(&nazwa_ascii, "-").trim_matches('-').to_owned();
            let plik_nazwa = if plik_nazwa.is_empty() {
                "dzwiek".to_owned()
            } else {
                plik_nazwa
            };
            sciezki.push((plik_nazwa, plik.to_owned(), true, nazwa.trim().to_owned()));
        }
    }
    struct Wejscie {
        rola: String,
        src: PathBuf,
        od: f64,
        out: f64,
        przypiete: bool,
        nazwa: String,
    }
    let mut wejscia: Vec<Wejscie> = Vec::new();
    for (rola, spec, przypiete, nazwa) in sciezki {
        let (src, od) = plik_od(&spec)?;
        if wejscia.iter().any(|w| w.rola == rola) {
            return Err(BladSkryptu::SystemExit(format!(
                "dwie ścieżki o nazwie {rola}: daj inne NAZWA w --audio"
            )));
        }
        let dl = match util::probe_edytor(&src).get("duration") {
            Some(v) if v.prawda() => edytor::float_or(Some(v), 0.0),
            _ => 0.0,
        };
        let out = edytor::zaokraglij(dl.min(dur - od), 3);
        if out < edytor::MIN_CLIP {
            return Err(BladSkryptu::SystemExit(format!(
                "{}: dźwięk zaczyna się za końcem filmu albo jest pusty",
                edytor::nazwa_sciezki(&src)
            )));
        }
        wejscia.push(Wejscie {
            rola,
            src,
            od,
            out,
            przypiete,
            nazwa,
        });
    }
    let lufs_arg = arg_f64(pola, "lufs");
    let lufs = if !wejscia.is_empty() && lufs_arg.is_some() {
        let audio: Vec<Dane> = wejscia
            .iter()
            .map(|w| {
                Dane::slownik([
                    ("src", Dane::Str(edytor::tekst_sciezki(&w.src))),
                    ("start", Dane::Float(w.od)),
                    ("in", Dane::Float(0.0)),
                    ("out", Dane::Float(w.out)),
                    ("volume", Dane::Float(1.0)),
                ])
            })
            .collect();
        glosnosc_sumy(&audio, dur)?
    } else {
        None
    };
    let g = match (lufs, lufs_arg) {
        (Some(l), Some(t)) => 10f64.powf((t - l) / 20.0),
        _ => 1.0,
    };
    for w in &wejscia {
        let dest = zlacz(&kat, &format!("{}.wav", w.rola));
        let vol = kopia_dzwieku(&w.src, &dest, Some(w.out), g)?;
        if vol > 2.0 {
            println!(
                "  ⚠ {}: za cichy nawet przy 200% głośności; całość będzie cichsza niż {} LUFS",
                w.nazwa,
                py_g(lufs_arg.unwrap_or(Z_KODU_LUFS))
            );
        }
        let mut item = Dane::pusty();
        item.set("id", Dane::Str(new_id("a")));
        item.set("src", Dane::Str(edytor::tekst_sciezki(&dest)));
        item.set("start", Dane::Float(edytor::zaokraglij(w.od, 3)));
        item.set("in", Dane::Float(0.0));
        item.set("out", Dane::Float(w.out));
        item.set("volume", Dane::Float(edytor::zaokraglij(2.0f64.min(vol), 3)));
        item.set("label", Dane::Str(w.nazwa.clone()));
        if w.przypiete {
            item.set("linked", Dane::Bool(true));
        }
        lista_mut(&mut proj, "audio")?.push(item);
        zrodla.set(&w.rola, Dane::Str(edytor::tekst_sciezki(&w.src)));
    }
    let pion_ = h > w;
    let napisy_opt = arg_tekst(pola, "napisy").filter(|s| !s.is_empty());
    let slowa_opt = arg_tekst(pola, "slowa").filter(|s| !s.is_empty());
    if napisy_opt.is_some() || slowa_opt.is_some() {
        let mut slowa: Option<Vec<Vec<Dane>>> = None;
        let mut plik_slowa: Option<String> = None;
        if let Some(sl) = &slowa_opt {
            let (plik_slow, od_slow) = od_spec(sl);
            let przes = od_slow.unwrap_or_else(|| glos_od.unwrap_or(0.0));
            let w_list = slowa_z_pliku(&sciezka(&plik_slow))?;
            let mut przesuniete = Vec::new();
            for w in w_list {
                let w0 = edytor::float_or(w.first(), 0.0) + przes;
                let w1 = edytor::float_or(w.get(1), 0.0) + przes;
                let mut nowy = vec![Dane::Float(w0), Dane::Float(w1)];
                nowy.extend(w.iter().skip(2).cloned());
                przesuniete.push(nowy);
            }
            slowa = Some(przesuniete);
            plik_slowa = Some(plik_slow);
        }
        let mut look = cap_default();
        scal(&mut look, &pion(&proj));
        for (arg, key) in [
            ("styl", "style"),
            ("kolor", "color"),
            ("tlo", "bg"),
            ("rozmiar", "size"),
            ("y", "y"),
        ] {
            match pola.get(arg) {
                Some(Value::String(s)) => {
                    look.set(key, Dane::Str(s.clone()));
                }
                Some(v) if v.is_number() && matches!(arg, "rozmiar" | "y") => {
                    if let Some(f) = v.as_f64() {
                        look.set(key, Dane::Float(f));
                    }
                }
                _ => {}
            }
        }
        if let Some(kroj) = arg_tekst(pola, "kroj")
            && let Some(font) = kroj_z_nazwy(Some(kroj.as_str()))?
        {
            look.set("font", Dane::Str(font));
        }
        let karaoke_opt = karaoke_z_arg(pola, argv);
        if let Some(k) = &karaoke_opt {
            look.set(
                "hl",
                Dane::Str(if k.is_empty() { KARAOKE_HL.to_owned() } else { k.clone() }),
            );
        }
        let srt_path = napisy_opt.as_ref().map(|s| sciezka(s));
        let linie = linie_napisow(
            srt_path.as_deref(),
            slowa.as_deref(),
            pion_,
            karaoke_opt.is_some(),
            best as f64,
            &granice[1..granice.len() - 1],
        )?;
        let ma_hl = look.get("hl").is_some_and(Dane::prawda);
        for ln in linie {
            let start = edytor::float_or(ln.get("start"), 0.0);
            if start >= dur - edytor::MIN_CLIP {
                continue;
            }
            let end = edytor::float_or(ln.get("end"), 0.0).min(dur);
            let mut entry = look.clone();
            entry.set("id", Dane::Str(new_id("t")));
            entry.set("cap", Dane::Bool(true));
            entry.set("start", Dane::Float(edytor::zaokraglij(start, 3)));
            entry.set("end", Dane::Float(edytor::zaokraglij(end, 3)));
            entry.set("text", ln.get("text").cloned().unwrap_or(Dane::Str(String::new())));
            if ma_hl && let Some(w) = ln.get("words").filter(|w| w.prawda()) {
                entry.set("words", w.clone());
            }
            lista_mut(&mut proj, "texts")?.push(entry);
        }
        let plik_do_zrodla = napisy_opt.clone().or(plik_slowa).unwrap_or_default();
        zrodla.set(
            "napisy",
            Dane::Str(edytor::tekst_sciezki(&edytor::resolve_sciezki(&sciezka(
                &plik_do_zrodla,
            )))),
        );
    }
    let mut zk = Dane::pusty();
    zk.set("zrodla", zrodla);
    zk.set("sciezki", Dane::Str(edytor::tekst_sciezki(&kat)));
    zk.set(
        "ciecia",
        Dane::List(granice[1..granice.len() - 1].iter().map(|x| Dane::Float(*x)).collect()),
    );
    if let (Some(l), Some(t)) = (lufs, lufs_arg) {
        zk.set("lufs_przed", Dane::Float(l));
        zk.set("lufs", Dane::Float(t));
    }
    if let Some(strona_s) = arg_tekst(pola, "strona").filter(|s| !s.is_empty()) {
        let strona = edytor::resolve_sciezki(&sciezka(&strona_s));
        if !strona.is_file() {
            return Err(BladSkryptu::SystemExit(format!(
                "--strona: nie ma strony {}",
                edytor::tekst_sciezki(&strona)
            )));
        }
        let mut st = Dane::pusty();
        st.set("plik", Dane::Str(edytor::tekst_sciezki(&strona)));
        st.set(
            "preset",
            Dane::Str(arg_tekst(pola, "preset").unwrap_or_else(|| "jarvo".to_owned())),
        );
        if let Some(opcje) = arg_tekst(pola, "html_opcje").filter(|s| !s.is_empty()) {
            st.set("opcje", Dane::Str(opcje));
        }
        let mut ujecia = Dane::pusty();
        ujecia.set(&edytor::tekst_sciezki(&cel), Dane::Float(0.0));
        zk.set("strona", st);
        zk.set("ujecia", ujecia);
        if let Some(wart) = wartosci_strony(&strona) {
            let mut param = Dane::pusty();
            param.set(&edytor::tekst_sciezki(&cel), wart);
            zk.set("parametry", param);
        }
    }
    proj.set("zKodu", zk);
    match edytor::normalize(&proj, &mut |s: &str| resolve(s)) {
        Ok(_) => {}
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Projekt,
            tekst,
        }) => {
            return Err(BladSkryptu::SystemExit(format!(
                "projekt nie przechodzi walidacji: {tekst}"
            )));
        }
        Err(e) => return Err(e.into()),
    }
    Ok(proj)
}

fn cmd_z_kodu(film: &Path, pola: &Map<String, Value>, argv: &[String]) -> Result<i32, BladSkryptu> {
    let suf = edytor::sufiks_sciezki(film).to_lowercase();
    if !edytor::VIDEO_EXT.contains(&suf.as_str()) {
        return Err(BladSkryptu::SystemExit(format!(
            "film to plik wideo (np. {}.mp4), nie {}",
            edytor::rdzen_sciezki(film),
            edytor::nazwa_sciezki(film)
        )));
    }
    if edytowany(film)? && !arg_flaga(pola, "nadpisz") {
        return Err(BladSkryptu::SystemExit(format!(
            "{}: projekt zmieniono po zbudowaniu (np. w edytorze HQ). Poprawiaj go poleceniami jarvo skrypt projekt albo zbuduj z --nadpisz, jeśli te zmiany mają zniknąć",
            edytor::nazwa_sciezki(film)
        )));
    }
    let mut proj = projekt_z_kodu(film, pola, argv)?;
    let pod = podpis(&proj, true);
    if let Some(zk) = proj.get_mut("zKodu") {
        zk.set("podpis", Dane::Str(pod));
    }
    save(film, &mut proj)?;
    let caps = lista_z(&proj, "texts")
        .iter()
        .filter(|t| t.get("cap").is_some_and(Dane::prawda))
        .count();
    println!("Projekt: {}", edytor::tekst_sciezki(&edytor::project_path(film)));
    let audio_opis = {
        let a = lista_z(&proj, "audio");
        if a.is_empty() {
            "bez dźwięku".to_owned()
        } else {
            a.iter()
                .map(|m| {
                    format!(
                        "{} {:.2}{}",
                        edytor::tekst_opcji(m.get("label")),
                        edytor::float_or(m.get("volume"), 1.0),
                        if m.get("linked").is_some_and(Dane::prawda) {
                            " (przypięte)"
                        } else {
                            ""
                        }
                    )
                })
                .collect::<Vec<_>>()
                .join(", ")
        }
    };
    let zk = proj.get("zKodu").cloned().unwrap_or_else(Dane::pusty);
    let lufs_czesc = match zk.get("lufs_przed").filter(|v| !matches!(v, Dane::Null)) {
        Some(v) => format!(
            " · suma {:.1} → {} LUFS",
            edytor::float_or(Some(v), 0.0),
            py_g(edytor::float_or(zk.get("lufs"), Z_KODU_LUFS))
        ),
        None => String::new(),
    };
    println!(
        "  obraz {:.2} s w {} ujęciach · {audio_opis} · {caps} napisów{lufs_czesc}",
        total(&proj),
        lista_z(&proj, "clips").len()
    );
    println!("  ścieżki: {}/", edytor::tekst_opcji(zk.get("sciezki")));
    let _ = std::io::stdout().flush();
    if arg_flaga(pola, "render") {
        let out_s = edytor::tekst_sciezki(film);
        if cmd_render(film, Some(out_s.as_str()))? != 0 {
            return Err(BladSkryptu::SystemExit("render projektu nie wyszedł".to_owned()));
        }
    } else {
        println!(
            "Film = render projektu: jarvo skrypt projekt render {} --out {}",
            edytor::tekst_sciezki(film),
            edytor::tekst_sciezki(film)
        );
    }
    Ok(0)
}

fn klip_po_id(proj: &Dane, id: &str) -> Result<usize, BladSkryptu> {
    let clips = lista_z(proj, "clips");
    let Some(idx) = clips
        .iter()
        .position(|x| x.get("id").and_then(Dane::as_str) == Some(id))
    else {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma klipu o id {id} (lista: jarvo skrypt projekt pokaz)"
        )));
    };
    let c = &clips[idx];
    let sp = predkosc_elementu(c)?;
    if c.get("kind").and_then(Dane::as_str) != Some("video") || sp != 1.0 {
        return Err(BladSkryptu::SystemExit(format!(
            "klip {id}: podmienić da się ujęcie wideo w zwykłym tempie (speed 1)"
        )));
    }
    Ok(idx)
}

fn chwila_strony(proj: &Dane, c: &Dane) -> Result<f64, BladSkryptu> {
    let src = edytor::tekst_opcji(c.get("src"));
    if let Some(uj) = proj.get("zKodu").and_then(|z| z.get("ujecia")).and_then(Dane::as_dict)
        && let Some(v) = uj.get(&src)
    {
        return Ok(edytor::float_z_dane(v)?);
    }
    Ok(0.0)
}

fn wartosci_strony(strona: &Path) -> Option<Dane> {
    let plik = zlacz(&edytor::rodzic_sciezki(strona), "parametry.json");
    let tekst = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10).ok()?;
    let v = parsuj_json(&tekst).ok()?;
    let Value::Object(m) = v else {
        return None;
    };
    let pola = m.get("pola").and_then(Value::as_array)?;
    let mut out = Dane::pusty();
    for p in pola {
        let Value::Object(pm) = p else { continue };
        let klucz = match pm.get("klucz") {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            Some(Value::Number(n)) if n.as_f64() != Some(0.0) => n.to_string(),
            Some(Value::Bool(true)) => "true".to_owned(),
            _ => continue,
        };
        let wart = match pm.get("wartosc") {
            Some(v) => edytor::dane_z_json(v),
            None => Dane::Null,
        };
        out.set(&klucz, wart);
    }
    if out.jako_dict().is_some_and(|m| !m.is_empty()) {
        Some(out)
    } else {
        None
    }
}

fn wstaw_ujecie(
    film: &Path,
    proj: &mut Dane,
    clip_idx: usize,
    plik: &Path,
    od_strony: Option<f64>,
) -> Result<PathBuf, BladSkryptu> {
    let c = proj
        .get("clips")
        .and_then(Dane::as_lista)
        .and_then(|l| l.get(clip_idx))
        .cloned()
        .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
    let dl = edytor::zaokraglij(
        edytor::float_or(c.get("out"), 0.0) - edytor::float_or(c.get("in"), 0.0),
        3,
    );
    let nowy = util::probe_edytor(plik);
    let stary = util::probe_edytor(&sciezka(&edytor::tekst_opcji(c.get("src"))));
    if !nowy.get("ok").is_some_and(Dane::prawda) || !nowy.get("duration").is_some_and(Dane::prawda) {
        return Err(BladSkryptu::SystemExit(format!(
            "nie mogę odczytać {}",
            edytor::tekst_sciezki(plik)
        )));
    }
    let fps_zrodlo = [stary.get("fps"), nowy.get("fps")]
        .into_iter()
        .flatten()
        .find(|v| v.prawda())
        .map(|v| edytor::float_or(Some(v), 30.0))
        .unwrap_or(30.0);
    let klatka = 1.0 / fps_zrodlo;
    let jest = edytor::float_z_dane(nowy.get("duration").unwrap_or(&Dane::Null))?;
    if !(dl - klatka / 2.0 <= jest && jest <= dl + 2.0 * klatka + 0.02) {
        return Err(BladSkryptu::SystemExit(format!(
            "ujęcie {} trwa {dl:.3} s, a {} {jest:.3} s: zrób plik tej samej długości (render tego zakresu strony: jarvo skrypt projekt popraw-ujecie); inną długość ujęcia ustawiasz w edytorze albo `tnij`/`wytnij`, potem podmiana",
            edytor::tekst_opcji(c.get("id")),
            edytor::nazwa_sciezki(plik)
        )));
    }
    let wymiary_rowne = |a: Option<&Dane>, b: Option<&Dane>| -> bool {
        match (a, b) {
            (None, None) => true,
            (Some(x), Some(y)) => x.rownosc(y),
            _ => false,
        }
    };
    if !(wymiary_rowne(nowy.get("w"), stary.get("w")) && wymiary_rowne(nowy.get("h"), stary.get("h"))) {
        return Err(BladSkryptu::SystemExit(format!(
            "{} ma {}×{}, ujęcie {}×{}: ten sam rozmiar kadru (np. ten sam --preset i --rozmiar co pierwszy render)",
            edytor::nazwa_sciezki(plik),
            edytor::tekst_opcji(nowy.get("w")),
            edytor::tekst_opcji(nowy.get("h")),
            edytor::tekst_opcji(stary.get("w")),
            edytor::tekst_opcji(stary.get("h"))
        )));
    }
    let kat = sciezki_dir(film);
    fs::create_dir_all(&kat).map_err(|e| BladSkryptu::from(Blad::systemu(e, &kat)))?;
    let mut k = 1;
    let cel = loop {
        let kandydat = zlacz(
            &kat,
            &format!(
                "ujecie-{}-{k}{}",
                edytor::tekst_opcji(c.get("id")),
                edytor::sufiks_sciezki(plik).to_lowercase()
            ),
        );
        if !kandydat.exists() {
            break kandydat;
        }
        k += 1;
    };
    let ff = ffmpeg_bin();
    let mut cmd: Vec<String> = vec![
        ff,
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
        "-i".to_owned(),
        edytor::tekst_sciezki(plik),
        "-map".to_owned(),
        "0:v:0".to_owned(),
        "-c:v".to_owned(),
        "copy".to_owned(),
        "-an".to_owned(),
    ];
    let suf = edytor::sufiks_sciezki(&cel).to_lowercase();
    if matches!(suf.as_str(), ".mp4" | ".mov" | ".m4v") {
        cmd.extend(["-movflags".to_owned(), "+faststart".to_owned()]);
    }
    cmd.push(edytor::tekst_sciezki(&cel));
    let r = uruchom_capture(&cmd)?;
    if proces::kod(r.status) != 0 {
        let stderr = String::from_utf8_lossy(&r.stderr);
        return Err(BladSkryptu::SystemExit(format!(
            "nie umiem skopiować ujęcia: {}",
            ogon_znakow(system::py_strip(&stderr), 300)
        )));
    }
    if let Some(od) = od_strony {
        let zk = klucz_dict_mut(proj, "zKodu")?;
        let uj = klucz_dict_mut(zk, "ujecia")?;
        uj.set(&edytor::tekst_sciezki(&cel), Dane::Float(edytor::zaokraglij(od, 3)));
    }
    if let Some(Dane::List(clips)) = proj.get_mut("clips")
        && let Some(x) = clips.get_mut(clip_idx)
    {
        x.set("src", Dane::Str(edytor::tekst_sciezki(&cel)));
        x.set("in", Dane::Float(0.0));
        x.set("out", Dane::Float(edytor::zaokraglij(dl.min(jest), 3)));
    }
    Ok(cel)
}

fn po_podmianie(
    film: &Path,
    proj: &mut Dane,
    clip_idx: usize,
    cel: &Path,
    bez_renderu: bool,
) -> Result<i32, BladSkryptu> {
    match edytor::normalize(proj, &mut |s: &str| resolve(s)) {
        Ok(_) => {}
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Projekt,
            tekst,
        }) => {
            return Err(BladSkryptu::SystemExit(format!(
                "projekt po podmianie nie przechodzi walidacji: {tekst}"
            )));
        }
        Err(e) => return Err(e.into()),
    }
    save(film, proj)?;
    let c = proj
        .get("clips")
        .and_then(Dane::as_lista)
        .and_then(|l| l.get(clip_idx))
        .cloned()
        .unwrap_or_else(Dane::pusty);
    println!(
        "  [{}] nowe źródło: {} ({:.2} s), oś bez zmian: {:.2} s",
        edytor::tekst_opcji(c.get("id")),
        edytor::nazwa_sciezki(cel),
        edytor::float_or(c.get("out"), 0.0),
        total(proj)
    );
    if bez_renderu {
        println!(
            "Film = render projektu: jarvo skrypt projekt render {} --out {}",
            edytor::tekst_sciezki(film),
            edytor::tekst_sciezki(film)
        );
        return Ok(0);
    }
    let out_s = edytor::tekst_sciezki(film);
    cmd_render(film, Some(out_s.as_str()))
}

fn cmd_podmien(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let mut proj = load(film)?;
    let id = arg_tekst_wymagany(pola, "id")?;
    let idx = klip_po_id(&proj, &id)?;
    let plik = edytor::resolve_sciezki(&sciezka(&arg_tekst_wymagany(pola, "plik")?));
    let cel = wstaw_ujecie(film, &mut proj, idx, &plik, None)?;
    po_podmianie(film, &mut proj, idx, &cel, arg_flaga(pola, "bez_renderu"))
}

/// Wstawia wyrenderowane ujęcie do projektu takiego, jaki leży na dysku po renderze: render trwa minuty i w tym
/// czasie projekt mógł zmienić edytor HQ. `przed` to klip, z którego zakresu powstał render.
fn wstaw_po_renderze(
    film: &Path,
    id: &str,
    przed: &Dane,
    plik: &Path,
    od: f64,
) -> Result<(Dane, usize, PathBuf), BladSkryptu> {
    let mut proj = load(film)?;
    let idx = klip_po_id(&proj, id)?;
    let clips = lista_z(&proj, "clips");
    let ten_sam = ["src", "in", "out"]
        .iter()
        .all(|k| match (clips[idx].get(k), przed.get(k)) {
            (Some(a), Some(b)) => a.rownosc(b),
            (a, b) => a.is_none() && b.is_none(),
        });
    if !ten_sam {
        return Err(BladSkryptu::SystemExit(format!(
            "klip {id} zmienił się w czasie renderu (np. w edytorze HQ), więc zostaje bez podmiany; powtórz popraw-ujecie"
        )));
    }
    let cel = wstaw_ujecie(film, &mut proj, idx, plik, Some(od))?;
    Ok((proj, idx, cel))
}

fn cmd_popraw_ujecie(film: &Path, pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let proj = load(film)?;
    let id = arg_tekst_wymagany(pola, "id")?;
    let idx = klip_po_id(&proj, &id)?;
    let c = lista_z(&proj, "clips").get(idx).cloned().unwrap_or_else(Dane::pusty);
    let zk = slownik_z(proj.get("zKodu"));
    let zs = slownik_z(zk.get("strona"));
    let strona_arg = arg_tekst(pola, "strona").filter(|s| !s.is_empty());
    let zs_plik = zs
        .get("plik")
        .filter(|v| v.prawda())
        .map(Dane::tekst)
        .filter(|s| !s.is_empty());
    if strona_arg.is_none() && zs_plik.is_none() {
        return Err(BladSkryptu::SystemExit(
            "podaj --strona anim.html (projekt nie zna strony: zbudowany bez z-kodu --strona)".to_owned(),
        ));
    }
    let src_c = edytor::tekst_opcji(c.get("src"));
    if zs_plik.is_some() {
        let ma = zk
            .get("ujecia")
            .and_then(Dane::as_dict)
            .is_some_and(|m| m.contains_key(&src_c));
        if !ma {
            return Err(BladSkryptu::SystemExit(format!(
                "klip {id}: jego obraz nie pochodzi ze strony animacji (np. klip dodany w edytorze)"
            )));
        }
    }
    let strona_s = strona_arg.or(zs_plik).unwrap_or_default();
    let strona = edytor::resolve_sciezki(&sciezka(&strona_s));
    if !strona.is_file() {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma strony: {}",
            edytor::tekst_sciezki(&strona)
        )));
    }
    let preset = arg_tekst(pola, "preset")
        .filter(|s| !s.is_empty())
        .or_else(|| {
            zs.get("preset")
                .filter(|v| v.prawda())
                .map(Dane::tekst)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_else(|| "jarvo".to_owned());
    let opcje = match arg_tekst(pola, "html_opcje") {
        Some(s) => s,
        None => zs.get("opcje").and_then(Dane::as_str).unwrap_or("").to_owned(),
    };
    let probe_c = util::probe_edytor(&sciezka(&src_c));
    let fps = if probe_c.get("fps").is_some_and(Dane::prawda) {
        edytor::float_or(probe_c.get("fps"), 30.0)
    } else if let Some(cv) = proj.get("canvas")
        && cv.get("fps").is_some_and(Dane::prawda)
    {
        edytor::float_or(cv.get("fps"), 30.0)
    } else {
        30.0
    };
    let od = edytor::zaokraglij(chwila_strony(&proj, &c)? + edytor::float_or(c.get("in"), 0.0), 4);
    let dl = edytor::zaokraglij(
        edytor::float_or(c.get("out"), 0.0) - edytor::float_or(c.get("in"), 0.0) + 1.0 / fps,
        4,
    );
    let kat = sciezki_dir(film);
    fs::create_dir_all(&kat).map_err(|e| BladSkryptu::from(Blad::systemu(e, &kat)))?;
    let tmp = zlacz(&kat, &format!(".render-{id}.mp4"));
    let html = shlex_split(&opcje)?;
    let exe = std::env::current_exe().map_err(|e| BladSkryptu::from(Blad::bez_sciezki(e)))?;
    let mut cmd: Vec<String> = vec![
        edytor::tekst_sciezki(&exe),
        "skrypt".to_owned(),
        "html_wideo".to_owned(),
        "wideo".to_owned(),
        edytor::tekst_sciezki(&strona),
        "--preset".to_owned(),
        preset,
        "--od".to_owned(),
        py_g(od),
        "--dlugosc".to_owned(),
        py_g(dl),
        "--fps".to_owned(),
        py_g(fps),
        "-o".to_owned(),
        edytor::tekst_sciezki(&tmp),
    ];
    cmd.extend(html);
    println!("▶ ujęcie {id}: strona {od:.2}–{:.2} s", od + dl);
    let _ = std::io::stdout().flush();
    let wynik_render = (|| -> Result<(), BladSkryptu> {
        let mut command = Command::new(cmd[0].as_str());
        command.args(&cmd[1..]);
        if arg_flaga(pola, "postep") {
            command.env("JARVO_HTML_POSTEP", "1");
        }
        let status = command
            .status()
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(cmd[0].as_str()))))?;
        if !status.success() {
            return Err(BladSkryptu::SystemExit(
                "render ujęcia nie wyszedł (jarvo skrypt html_wideo)".to_owned(),
            ));
        }
        Ok(())
    })();
    if let Err(e) = wynik_render {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    let wynik = wstaw_po_renderze(film, &id, &c, &tmp, od);
    let _ = fs::remove_file(&tmp);
    let (mut proj, idx, cel) = wynik?;
    if let Some(wart) = wartosci_strony(&strona) {
        let zk = klucz_dict_mut(&mut proj, "zKodu")?;
        let param = klucz_dict_mut(zk, "parametry")?;
        param.set(&edytor::tekst_sciezki(&cel), wart);
    }
    po_podmianie(film, &mut proj, idx, &cel, arg_flaga(pola, "bez_renderu"))
}

// ------------------------------------------------------------------ główne

const BEZ_RECENZJI: [&str; 7] = [
    "pokaz",
    "sprawdz",
    "render",
    "uwaga",
    "slychac",
    "z-kodu",
    "eksport-nle",
];

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    if cmd == "dzwieki" {
        return cmd_dzwieki(&pola);
    }
    let film_arg = pola.get("film").and_then(Value::as_str).map(str::to_owned);
    if cmd == "slychac" && film_arg.is_none() {
        return cmd_slychac(None, &pola, argv);
    }
    let film_raw = film_arg.ok_or_else(|| traceback("KeyError", "'film'"))?;
    let film = edytor::resolve_sciezki(&sciezka(&film_raw));
    if !film.is_file() && !(cmd == "z-kodu" && film.parent().is_some_and(|p| p.is_dir())) {
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma filmu: {}",
            edytor::tekst_sciezki(&film)
        )));
    }
    {
        let mut mapa = PRZED_ZAPISEM.lock().unwrap_or_else(|e| e.into_inner());
        mapa.remove(&film);
    }
    let powod = arg_tekst(&pola, "powod");
    let wynik = match cmd.as_str() {
        "pokaz" => cmd_pokaz(&film, &pola),
        "dodaj-audio" => cmd_dodaj_audio(&film, &pola),
        "dzwiek" => cmd_dzwiek(&film, &pola),
        "sciszanie" => cmd_sciszanie(&film, &pola),
        "efekt" => cmd_efekt(&film, &pola),
        "dodaj-tekst" => cmd_dodaj_tekst(&film, &pola),
        "dodaj-klip" => cmd_dodaj_klip(&film, &pola),
        "kadr" => cmd_kadr(&film, &pola),
        "kolor" => cmd_kolor(&film, &pola),
        "glos" => cmd_glos(&film, &pola),
        "napisy" => cmd_napisy(&film, &pola, argv),
        "przejscie" => cmd_przejscie(&film, &pola),
        "tnij" => cmd_tnij(&film, &pola),
        "wytnij" => cmd_wytnij(&film, &pola),
        "dodaj-dzwiek" => cmd_dodaj_dzwiek(&film, &pola),
        "zdanie" => cmd_zdanie(&film, &pola),
        "seria" => cmd_seria(&film, &pola),
        "slychac" => cmd_slychac(Some(film.as_path()), &pola, argv),
        "wyodrebnij" => cmd_wyodrebnij(&film, &pola),
        "lektor" => cmd_lektor(&film, &pola),
        "usun" => cmd_usun(&film, &pola),
        "uwaga" => cmd_uwaga(&film, &pola),
        "z-kodu" => cmd_z_kodu(&film, &pola, argv),
        "popraw-ujecie" => cmd_popraw_ujecie(&film, &pola),
        "podmien" => cmd_podmien(&film, &pola),
        "sprawdz" => cmd_sprawdz(&film, &pola),
        "eksport-nle" => cmd_eksport_nle(&film, &pola),
        "render" => {
            let out = arg_tekst(&pola, "out");
            cmd_render(&film, out.as_deref().filter(|s| !s.is_empty()))
        }
        inne => Err(BladSkryptu::SystemExit(format!("nieznane polecenie: {inne}"))),
    };
    if BEZ_RECENZJI.contains(&cmd.as_str()) {
        return wynik;
    }
    let zmiana = zapisz_zmiane(&film, &cmd, powod.as_deref(), "jarvo skrypt projekt", argv);
    zmiana?;
    wynik
}

/// Uruchamia `jarvo skrypt projekt` z argumentami `argv` (bez nazwy skryptu).
pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}

#[cfg(test)]
mod testy_eksportu {
    use super::*;
    use crate::eksport_nle::Edytor as _;

    #[test]
    fn eksport_nle_znajduje_audio_projektu() {
        let t = crate::testowe::Katalog::nowy();
        let (film, dzwiek) = (t.sciezka().join("f.mp4"), t.sciezka().join("m.wav"));
        std::fs::write(&film, "x").unwrap();
        std::fs::write(&dzwiek, "x").unwrap();
        let projekt = serde_json::json!({
            "clips": [{"src": film, "in": 0, "out": 4}],
            "audio": [{"id": "a1", "label": "Muzyka", "src": dzwiek, "in": 0, "out": 2, "start": 1}],
        });
        let mut ed = EdytorProjektu {
            ctx: edytor::Kontekst::nowy(t.sciezka()),
        };
        let norma = ed.normalize(&projekt).unwrap();
        let wynik = eksport_nle::dopasuj_audio(
            projekt["audio"].as_array().unwrap(),
            norma["audio"].as_array().unwrap(),
            &mut |s: &str| ed.resolve_wartosc(s),
        )
        .unwrap();
        assert_eq!(wynik[0]["id"], "a1");
    }

    #[test]
    fn render_ujecia_nie_cofa_zmian_z_edytora() {
        if crate::testowe::bez_ffmpeg() {
            return;
        }
        let t = crate::testowe::Katalog::nowy();
        let plik = |nazwa: &str| t.sciezka().join(nazwa);
        let (film, ujecie, render) = (plik("film.mp4"), plik("ujecie.mp4"), plik("render.mp4"));
        for p in [&film, &ujecie, &render] {
            crate::testowe::lavfi("testsrc=s=64x64:r=10:d=2", &[], p);
        }
        let zapisz = |teksty: Value, koniec: f64| {
            let projekt = serde_json::json!({
                "rev": 3,
                "canvas": {"w": 64, "h": 64, "fps": 10},
                "clips": [{"id": "c1", "src": ujecie, "kind": "video", "in": 0, "out": koniec, "speed": 1}],
                "texts": teksty,
            });
            fs::write(edytor::project_path(&film), projekt.to_string()).unwrap();
        };
        zapisz(serde_json::json!([]), 2.0);
        let przed = lista_z(&load(&film).unwrap(), "clips")[0].clone();

        // W czasie renderu właściciel dopisuje napis w edytorze.
        zapisz(serde_json::json!([{"id": "t1", "text": "Nowy napis"}]), 2.0);
        let (proj, idx, cel) = wstaw_po_renderze(&film, "c1", &przed, &render, 0.0).unwrap();
        assert_eq!(lista_z(&proj, "texts").len(), 1, "napis z edytora zniknął");
        assert_eq!(
            edytor::tekst_opcji(lista_z(&proj, "clips")[idx].get("src")),
            edytor::tekst_sciezki(&cel)
        );

        // Skrócony w tym czasie klip nie dostaje obrazu ze starego zakresu.
        zapisz(serde_json::json!([]), 1.9);
        assert!(matches!(
            wstaw_po_renderze(&film, "c1", &przed, &render, 0.0),
            Err(BladSkryptu::SystemExit(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn urwane_wyodrebnianie_nie_zostawia_dzwieku() {
        use std::os::unix::fs::PermissionsExt;

        let t = crate::testowe::Katalog::nowy();
        let programy = t.sciezka().join("bin");
        fs::create_dir(&programy).unwrap();
        // ffprobe znajduje dźwięk, a ffmpeg zapisuje początek pliku i kończy błędem.
        for (nazwa, tresc) in [
            (
                "ffprobe",
                r#"echo '{"format":{"duration":"4"},"streams":[{"codec_type":"audio","codec_name":"aac"}]}'"#,
            ),
            (
                "ffmpeg",
                r#"for cel; do :; done; printf ucięte > "$cel"; echo 'No space left' >&2; exit 1"#,
            ),
        ] {
            let p = programy.join(nazwa);
            fs::write(&p, format!("#!/bin/sh\n{tresc}\n")).unwrap();
            fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut path = programy.into_os_string();
        path.push(":/usr/bin:/bin");
        if crate::testowe::w_osobnym_procesie(
            "projekt::testy_eksportu::urwane_wyodrebnianie_nie_zostawia_dzwieku",
            &[("PATH", &path)],
        )
        .is_some()
        {
            return;
        }
        let film = t.sciezka().join("film.mp4");
        fs::write(&film, "x").unwrap();
        let Err(BladSkryptu::SystemExit(blad)) = wyodrebnij_plik(&film, &film) else {
            panic!("błąd ffmpeg przeszedł jako gotowy dźwięk");
        };
        assert!(blad.contains("No space left"), "{blad}");
        let dzwieki = edytor::wyodrebnij_cel(&film, &film).parent().unwrap().to_path_buf();
        assert_eq!(fs::read_dir(dzwieki).unwrap().count(), 0);
    }
}
