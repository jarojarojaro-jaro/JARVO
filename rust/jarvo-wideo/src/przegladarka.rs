//! Wspólny sterownik przeglądarki dla `html_wideo`, `assety` i `zywy_schemat`: stały proces Node z Playwright
//! (ten sam co w `projekt.rs`, ale z pełnym sterowaniem stroną: nawigacja, zrzuty, zdarzenia strony, CDP).
//! Chrome headless z `narzedzia::wymagaj_przegladarki` i środowiskiem `wideo_lib::env_przegladarki(env_krojow)`.

use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Map, Number, Value};

use jarvo_rdzen::Blad;
use jarvo_rdzen::system;

use crate::bledy::{BladSkryptu, traceback};
use crate::edytor;
use crate::narzedzia;
use crate::projekt;
use crate::wideo_lib as wl;

/// Argumenty Chrome headless (te same co w `html_wideo.py`: płótno 2D na CPU, WebGL SwiftShader, autoplay).
pub const ARGS_PRZEGLADARKI: [&str; 7] = [
    "--enable-webgl",
    "--ignore-gpu-blocklist",
    "--use-angle=swiftshader",
    "--enable-unsafe-swiftshader",
    "--disable-accelerated-2d-canvas",
    "--autoplay-policy=no-user-gesture-required",
    "--allow-file-access-from-files",
];

const DRIVER_JS: &str = r##"
const readline = require('readline');
const fs = require('fs');
let chromium;
try { ({ chromium } = require('playwright')); } catch (e) { console.error(String(e && e.stack ? e.stack : e)); process.exit(1); }
const errText = (e) => {
  let s = (e && e.message) ? e.message : String(e);
  s = s.replace(/^page\.waitForFunction:/, 'Page.wait_for_function:')
       .replace(/^page\.waitForTimeout:/, 'Page.wait_for_timeout:')
       .replace(/^page\.goto:/, 'Page.goto:')
       .replace(/^page\.evaluate:/, 'Page.evaluate:')
       .replace(/^page\.screenshot:/, 'Page.screenshot:')
       .replace(/^page\.setViewportSize:/, 'Page.set_viewport_size:')
       .replace(/^locator\.screenshot:/, 'Locator.screenshot:');
  return s;
};
(async () => {
  let browser = null, page = null, cdp = null, ctx = null;
  const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
  const send = (o) => { process.stdout.write(JSON.stringify(o) + '\n'); };
  const runEval = async (js, arg) => page.evaluate(({ js, arg }) => {
    const fn = (0, eval)('(' + js + ')');
    return typeof fn === 'function' ? fn(arg) : fn;
  }, { js, arg });
  const handle = async (cmd) => {
    try {
      if (cmd.op === 'init') {
        browser = await chromium.launch({ executablePath: cmd.exe, env: cmd.env, args: cmd.args });
        send({ ok: true });
      } else if (cmd.op === 'new_page') {
        if (page) { try { await page.close(); } catch (e) {} page = null; }
        cdp = null;
        page = await browser.newPage({ viewport: { width: cmd.width, height: cmd.height }, deviceScaleFactor: cmd.scale });
        page.on('pageerror', (e) => send({ op: 'event', name: 'pageerror', text: (e && e.message) ? e.message : String(e) }));
        page.on('response', (r) => {
          if (r.status() >= 400) {
            let sciezka = r.url();
            try { sciezka = new URL(r.url()).pathname; } catch (e) {}
            send({ op: 'event', name: 'response', url: r.url(), status: r.status(), path: sciezka });
          }
        });
        page.on('requestfailed', (r) => {
          const f = r.failure();
          send({ op: 'event', name: 'requestfailed', url: r.url(), failure: f == null ? 'None' : String(f) });
        });
        page.setDefaultTimeout(cmd.timeout);
        send({ ok: true });
      } else if (cmd.op === 'close_page') {
        if (page) { try { await page.close(); } catch (e) {} }
        page = null; cdp = null;
        send({ ok: true });
      } else if (cmd.op === 'goto') {
        try {
          const opts = { waitUntil: cmd.wait_until };
          if (cmd.timeout !== null && cmd.timeout !== undefined) opts.timeout = cmd.timeout;
          await page.goto(cmd.url, opts);
          send({ ok: true, blad: null });
        } catch (e) { send({ ok: true, blad: errText(e) }); }
      } else if (cmd.op === 'eval') {
        const r = await runEval(cmd.js, cmd.arg);
        send({ ok: true, result: r === undefined ? null : r });
      } else if (cmd.op === 'wait_function') {
        try {
          await page.waitForFunction(cmd.condition, null, { timeout: cmd.timeout });
          send({ ok: true, timeout: false });
        } catch (e) {
          if (e && (e.name === 'TimeoutError' || /Timeout .* exceeded/.test(String(e.message || '')))) {
            send({ ok: true, timeout: true });
          } else { throw e; }
        }
      } else if (cmd.op === 'wait_timeout') {
        await page.waitForTimeout(cmd.ms);
        send({ ok: true });
      } else if (cmd.op === 'set_viewport') {
        await page.setViewportSize({ width: cmd.width, height: cmd.height });
        send({ ok: true });
      } else if (cmd.op === 'viewport_size') {
        const v = page.viewportSize();
        send({ ok: true, width: v ? v.width : null, height: v ? v.height : null });
      } else if (cmd.op === 'screenshot') {
        const opts = {};
        if (cmd.path) opts.path = cmd.path;
        if (cmd.type) opts.type = cmd.type;
        if (cmd.quality !== null && cmd.quality !== undefined) opts.quality = cmd.quality;
        if (cmd.omit_background) opts.omitBackground = true;
        if (cmd.animations) opts.animations = cmd.animations;
        if (cmd.caret) opts.caret = cmd.caret;
        if (cmd.clip) opts.clip = cmd.clip;
        if (cmd.full_page) opts.fullPage = true;
        if (cmd.timeout !== null && cmd.timeout !== undefined) opts.timeout = cmd.timeout;
        const buf = await page.screenshot(opts);
        if (cmd.zwroc) send({ ok: true, data: buf.toString('base64') });
        else send({ ok: true });
      } else if (cmd.op === 'element_screenshot') {
        try {
          const opts = { path: cmd.path };
          if (cmd.omit_background) opts.omitBackground = true;
          if (cmd.animations) opts.animations = cmd.animations;
          if (cmd.timeout !== null && cmd.timeout !== undefined) opts.timeout = cmd.timeout;
          let loc = page.locator(cmd.selector);
          if (cmd.first) loc = loc.first();
          await loc.screenshot(opts);
          send({ ok: true, blad: null });
        } catch (e) { send({ ok: true, blad: errText(e) }); }
      } else if (cmd.op === 'cdp_init') {
        try {
          cdp = await page.context().newCDPSession(page);
          send({ ok: true, dostepny: true });
        } catch (e) {
          cdp = null;
          send({ ok: true, dostepny: false });
        }
      } else if (cmd.op === 'cdp_shot') {
        const r = await cdp.send('Page.captureScreenshot', { format: 'png', optimizeForSpeed: true });
        fs.writeFileSync(cmd.path, Buffer.from(r.data, 'base64'));
        send({ ok: true });
      } else if (cmd.op === 'element_info') {
        const el = await page.$(cmd.selector);
        if (!el) { send({ ok: true, istnieje: false, box: null, tekst: '' }); return; }
        const box = await el.boundingBox();
        let tekst = '';
        if (box) { try { tekst = await el.innerText(); } catch (e) { tekst = ''; } }
        send({ ok: true, istnieje: true, box, tekst: tekst || '' });
      } else if (cmd.op === 'set_attr') {
        await page.$eval(cmd.selector, (el, v) => el.setAttribute(v[0], v[1]), [cmd.attr, cmd.value]);
        send({ ok: true });
      } else if (cmd.op === 'new_context') {
        if (ctx) { try { await ctx.close(); } catch (e) {} ctx = null; }
        const opts = { viewport: { width: cmd.width, height: cmd.height }, deviceScaleFactor: cmd.scale };
        if (cmd.video_dir) { opts.recordVideoDir = cmd.video_dir; opts.recordVideoSize = { width: cmd.vw, height: cmd.vh }; }
        ctx = await browser.newContext(opts);
        page = await ctx.newPage();
        page.on('pageerror', (e) => send({ op: 'event', name: 'pageerror', text: (e && e.message) ? e.message : String(e) }));
        page.on('response', (r) => {
          if (r.status() >= 400) {
            let sciezka = r.url();
            try { sciezka = new URL(r.url()).pathname; } catch (e) {}
            send({ op: 'event', name: 'response', url: r.url(), status: r.status(), path: sciezka });
          }
        });
        page.on('requestfailed', (r) => {
          const f = r.failure();
          send({ op: 'event', name: 'requestfailed', url: r.url(), failure: f == null ? 'None' : String(f) });
        });
        page.setDefaultTimeout(cmd.timeout);
        send({ ok: true });
      } else if (cmd.op === 'ctx_close') {
        let video = null;
        try { if (page) video = page.video(); } catch (e) { video = null; }
        if (ctx) { try { await ctx.close(); } catch (e) {} }
        let path = null;
        if (video) { try { path = await video.path(); } catch (e) { path = null; } }
        ctx = null; page = null; cdp = null;
        send({ ok: true, path });
      } else if (cmd.op === 'page_title') {
        send({ ok: true, title: await page.title() });
      } else if (cmd.op === 'page_url') {
        send({ ok: true, url: page.url() });
      } else if (cmd.op === 'wait_load') {
        try {
          if (cmd.timeout !== null && cmd.timeout !== undefined) await page.waitForLoadState(cmd.state, { timeout: cmd.timeout });
          else await page.waitForLoadState(cmd.state);
          send({ ok: true, timeout: false });
        } catch (e) { send({ ok: true, timeout: true }); }
      } else if (cmd.op === 'loc_wait') {
        try {
          await page.locator(cmd.selector).first().waitFor({ state: 'visible', timeout: cmd.timeout });
          send({ ok: true, found: true });
        } catch (e) { send({ ok: true, found: false }); }
      } else if (cmd.op === 'loc_count') {
        send({ ok: true, count: await page.locator(cmd.selector).count() });
      } else if (cmd.op === 'loc_visible') {
        send({ ok: true, visible: await page.locator(cmd.selector).nth(cmd.idx).isVisible() });
      } else if (cmd.op === 'loc_scroll_box') {
        const loc = page.locator(cmd.selector).nth(cmd.idx);
        await loc.scrollIntoViewIfNeeded();
        const box = await loc.boundingBox();
        send({ ok: true, box });
      } else if (cmd.op === 'loc_scroll_if_needed') {
        await page.locator(cmd.selector).nth(cmd.idx).scrollIntoViewIfNeeded();
        send({ ok: true });
      } else if (cmd.op === 'loc_box') {
        const box = await page.locator(cmd.selector).nth(cmd.idx).boundingBox();
        send({ ok: true, box });
      } else if (cmd.op === 'loc_scroll_center') {
        await page.locator(cmd.selector).nth(cmd.idx).evaluate("el => el.scrollIntoView({behavior: 'smooth', block: 'center'})");
        send({ ok: true });
      } else if (cmd.op === 'loc_click') {
        await page.locator(cmd.selector).nth(cmd.idx).click();
        send({ ok: true });
      } else if (cmd.op === 'loc_fill') {
        await page.locator(cmd.selector).nth(cmd.idx).fill(cmd.tekst);
        send({ ok: true });
      } else if (cmd.op === 'loc_press') {
        await page.locator(cmd.selector).nth(cmd.idx).pressSequentially(cmd.tekst, { delay: cmd.delay });
        send({ ok: true });
      } else if (cmd.op === 'loc_select') {
        await page.locator(cmd.selector).nth(cmd.idx).selectOption({ label: cmd.label });
        send({ ok: true });
      } else if (cmd.op === 'loc_options') {
        const texts = await page.locator(cmd.selector).nth(cmd.idx).locator('option').allInnerTexts();
        send({ ok: true, texts });
      } else if (cmd.op === 'mouse_move') {
        if (cmd.steps !== null && cmd.steps !== undefined) await page.mouse.move(cmd.x, cmd.y, { steps: cmd.steps });
        else await page.mouse.move(cmd.x, cmd.y);
        send({ ok: true });
      } else if (cmd.op === 'mouse_wheel') {
        await page.mouse.wheel(0, cmd.dy);
        send({ ok: true });
      } else if (cmd.op === 'close') {
        if (browser) { try { await browser.close(); } catch (e) {} }
        browser = null; page = null; cdp = null;
        send({ ok: true });
        rl.close();
      } else {
        send({ ok: false, error: 'nieznana operacja: ' + String(cmd.op) });
      }
    } catch (e) {
      send({ ok: false, error: errText(e) });
    }
  };
  rl.on('line', (line) => {
    if (!line.trim()) return;
    let cmd;
    try { cmd = JSON.parse(line); } catch (e) { send({ ok: false, error: String(e) }); return; }
    handle(cmd);
  });
})();
"##;

fn f64_value(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

pub(crate) fn blad_przegladarki(tekst: impl Into<String>) -> BladSkryptu {
    traceback("playwright._impl._errors.Error", tekst)
}

#[derive(Clone, Debug)]
pub(crate) struct OpcjeStrony {
    pub szer: i64,
    pub wys: i64,
    pub skala: f64,
    pub timeout_ms: i64,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct OpcjeZrzutu {
    pub path: Option<PathBuf>,
    pub typ: Option<String>,
    pub quality: Option<i64>,
    pub omit_background: bool,
    pub animations: Option<String>,
    pub caret: Option<String>,
    pub clip: Option<(f64, f64, f64, f64)>,
    pub full_page: bool,
    pub timeout: Option<i64>,
    pub zwroc: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct ElementInfo {
    pub box_: Option<(f64, f64, f64, f64)>,
    pub tekst: String,
}

pub(crate) struct Przegladarka {
    dziecko: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    stderr: Arc<Mutex<String>>,
    czytnik_stderr: Option<thread::JoinHandle<()>>,
    zamknieta: bool,
    ma_strone: bool,
    bledy: Vec<String>,
    zasoby: Vec<String>,
}

impl Przegladarka {
    /// Uruchamia Chrome headless przez Playwright z Node (wspólny `narzedzia::NODE/node_modules`).
    pub(crate) fn start() -> Result<Self, BladSkryptu> {
        let exe = projekt::ensure_playwright_komunikat("brak playwright w Pythonie")?;
        let env_krojow = wl::env_krojow(None)?;
        let env_map = wl::env_przegladarki(Some(&env_krojow))?;
        let mut env_val = Map::new();
        for (k, v) in env_map {
            env_val.insert(k, Value::String(v));
        }
        let node = system::ktory(OsStr::new("node"), None)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| "node".to_owned());
        let node_modules = narzedzia::NODE.join("node_modules");
        let mut dziecko = Command::new(node.as_str())
            .arg("-e")
            .arg(DRIVER_JS)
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
        let stderr_buf = Arc::new(Mutex::new(String::new()));
        let mut czytnik_stderr = None;
        if let Some(mut e) = dziecko.stderr.take() {
            let buf = Arc::clone(&stderr_buf);
            czytnik_stderr = Some(thread::spawn(move || {
                let mut tekst = String::new();
                let _ = e.read_to_string(&mut tekst);
                if let Ok(mut b) = buf.lock() {
                    b.push_str(&tekst);
                }
            }));
        }
        let mut strona = Przegladarka {
            dziecko,
            stdin,
            stdout: BufReader::new(stdout),
            stderr: stderr_buf,
            czytnik_stderr,
            zamknieta: false,
            ma_strone: false,
            bledy: Vec::new(),
            zasoby: Vec::new(),
        };
        let args: Vec<Value> = ARGS_PRZEGLADARKI
            .iter()
            .map(|a| Value::String((*a).to_owned()))
            .collect();
        let init = serde_json::json!({
            "op": "init",
            "exe": exe,
            "env": Value::Object(env_val),
            "args": args,
        });
        strona.wyslij(&init)?;
        Ok(strona)
    }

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
                if let Some(h) = self.czytnik_stderr.take() {
                    let _ = h.join();
                }
                let err = self.stderr.lock().map(|s| (*s).clone()).unwrap_or_default();
                let err = err.trim();
                return Err(blad_przegladarki(if err.is_empty() {
                    "przeglądarka zakończyła proces".to_owned()
                } else {
                    err.to_owned()
                }));
            }
            let v: Value = serde_json::from_str(linia.trim())
                .map_err(|e| blad_przegladarki(format!("zły JSON od przeglądarki: {e}")))?;
            if v.get("op").and_then(Value::as_str) == Some("event") {
                self.obsluz_zdarzenie(&v);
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
            return Err(blad_przegladarki(err));
        }
    }

    fn obsluz_zdarzenie(&mut self, v: &Value) {
        let nazwa = v.get("name").and_then(Value::as_str).unwrap_or("");
        match nazwa {
            "pageerror" => {
                if let Some(t) = v.get("text").and_then(Value::as_str) {
                    self.bledy.push(t.to_owned());
                }
            }
            "response" => {
                let url = v.get("url").and_then(Value::as_str).unwrap_or("");
                let status = v.get("status").and_then(Value::as_i64).unwrap_or(0);
                if status >= 400 {
                    if !url.ends_with("/favicon.ico") {
                        let sciezka = v.get("path").and_then(Value::as_str).unwrap_or(url);
                        self.bledy.push(format!("brak pliku {sciezka} (HTTP {status})"));
                    }
                    self.zasoby.push(format!("{url} (HTTP {status})"));
                }
            }
            "requestfailed" => {
                let url = v.get("url").and_then(Value::as_str).unwrap_or("");
                let failure = v.get("failure").and_then(Value::as_str).unwrap_or("None");
                self.zasoby.push(format!("{url} ({failure})"));
            }
            _ => {}
        }
    }

    pub(crate) fn nowa_strona(&mut self, opcje: &OpcjeStrony) -> Result<(), BladSkryptu> {
        self.bledy.clear();
        self.zasoby.clear();
        let cmd = serde_json::json!({
            "op": "new_page",
            "width": opcje.szer,
            "height": opcje.wys,
            "scale": opcje.skala,
            "timeout": opcje.timeout_ms,
        });
        self.wyslij(&cmd)?;
        self.ma_strone = true;
        Ok(())
    }

    pub(crate) fn zamknij_strone(&mut self) -> Result<(), BladSkryptu> {
        if !self.ma_strone {
            return Ok(());
        }
        let cmd = serde_json::json!({"op": "close_page"});
        self.wyslij(&cmd)?;
        self.ma_strone = false;
        Ok(())
    }

    /// `page.goto(...)`: `Ok(None)` sukces, `Ok(Some(komunikat))` błąd strony (np. timeout).
    pub(crate) fn goto(
        &mut self,
        url: &str,
        wait_until: &str,
        timeout: Option<i64>,
    ) -> Result<Option<String>, BladSkryptu> {
        let cmd = serde_json::json!({
            "op": "goto",
            "url": url,
            "wait_until": wait_until,
            "timeout": timeout,
        });
        let odp = self.wyslij(&cmd)?;
        match odp.get("blad") {
            Some(Value::String(s)) => Ok(Some(s.clone())),
            _ => Ok(None),
        }
    }

    pub(crate) fn evaluate(&mut self, js: &str, arg: Value) -> Result<Value, BladSkryptu> {
        let cmd = serde_json::json!({"op": "eval", "js": js, "arg": arg});
        let odp = self.wyslij(&cmd)?;
        Ok(odp.get("result").cloned().unwrap_or(Value::Null))
    }

    /// `page.wait_for_function(warunek, timeout)`: `Ok(false)` = minął czas, `Ok(true)` = warunek spełniony.
    pub(crate) fn wait_for_function(&mut self, warunek: &str, timeout_ms: i64) -> Result<bool, BladSkryptu> {
        let cmd = serde_json::json!({
            "op": "wait_function",
            "condition": warunek,
            "timeout": timeout_ms,
        });
        let odp = self.wyslij(&cmd)?;
        Ok(odp.get("timeout").and_then(Value::as_bool) != Some(true))
    }

    pub(crate) fn wait_for_timeout(&mut self, ms: i64) -> Result<(), BladSkryptu> {
        let cmd = serde_json::json!({"op": "wait_timeout", "ms": ms});
        self.wyslij(&cmd)?;
        Ok(())
    }

    pub(crate) fn set_viewport(&mut self, szer: i64, wys: i64) -> Result<(), BladSkryptu> {
        let cmd = serde_json::json!({"op": "set_viewport", "width": szer, "height": wys});
        self.wyslij(&cmd)?;
        Ok(())
    }

    pub(crate) fn viewport_size(&mut self) -> Result<(i64, i64), BladSkryptu> {
        let odp = self.wyslij(&serde_json::json!({"op": "viewport_size"}))?;
        let szer = odp.get("width").and_then(Value::as_i64);
        let wys = odp.get("height").and_then(Value::as_i64);
        match (szer, wys) {
            (Some(w), Some(h)) => Ok((w, h)),
            _ => Err(traceback("TypeError", "'NoneType' object is not subscriptable")),
        }
    }

    pub(crate) fn screenshot(&mut self, opcje: &OpcjeZrzutu) -> Result<Option<Vec<u8>>, BladSkryptu> {
        let mut cmd = Map::new();
        cmd.insert("op".to_owned(), Value::String("screenshot".to_owned()));
        if let Some(p) = &opcje.path {
            cmd.insert("path".to_owned(), Value::String(edytor::tekst_sciezki(p)));
        }
        if let Some(t) = &opcje.typ {
            cmd.insert("type".to_owned(), Value::String(t.clone()));
        }
        if let Some(q) = opcje.quality {
            cmd.insert("quality".to_owned(), Value::from(q));
        }
        if opcje.omit_background {
            cmd.insert("omit_background".to_owned(), Value::Bool(true));
        }
        if let Some(a) = &opcje.animations {
            cmd.insert("animations".to_owned(), Value::String(a.clone()));
        }
        if let Some(c) = &opcje.caret {
            cmd.insert("caret".to_owned(), Value::String(c.clone()));
        }
        if let Some((x, y, w, h)) = opcje.clip {
            cmd.insert(
                "clip".to_owned(),
                serde_json::json!({"x": f64_value(x), "y": f64_value(y), "width": f64_value(w), "height": f64_value(h)}),
            );
        }
        if opcje.full_page {
            cmd.insert("full_page".to_owned(), Value::Bool(true));
        }
        if let Some(t) = opcje.timeout {
            cmd.insert("timeout".to_owned(), Value::from(t));
        }
        if opcje.zwroc {
            cmd.insert("zwroc".to_owned(), Value::Bool(true));
        }
        let odp = self.wyslij(&Value::Object(cmd))?;
        if opcje.zwroc {
            let data = odp.get("data").and_then(Value::as_str).unwrap_or("");
            let bajty = base64::engine::general_purpose::STANDARD
                .decode(data)
                .map_err(|e| traceback("binascii.Error", e.to_string()))?;
            Ok(Some(bajty))
        } else {
            Ok(None)
        }
    }

    /// Zrzut elementu (locator); błąd elementu wraca jako `Ok(Some(komunikat))` (wycinek nie przerywa zrzutu).
    pub(crate) fn screenshot_element(
        &mut self,
        selektor: &str,
        opcje: &OpcjeZrzutu,
        pierwszy: bool,
    ) -> Result<Option<String>, BladSkryptu> {
        let mut cmd = Map::new();
        cmd.insert("op".to_owned(), Value::String("element_screenshot".to_owned()));
        cmd.insert("selector".to_owned(), Value::String(selektor.to_owned()));
        cmd.insert(
            "path".to_owned(),
            Value::String(
                opcje
                    .path
                    .as_ref()
                    .map(|p| edytor::tekst_sciezki(p))
                    .unwrap_or_default(),
            ),
        );
        if opcje.omit_background {
            cmd.insert("omit_background".to_owned(), Value::Bool(true));
        }
        if let Some(a) = &opcje.animations {
            cmd.insert("animations".to_owned(), Value::String(a.clone()));
        }
        if let Some(t) = opcje.timeout {
            cmd.insert("timeout".to_owned(), Value::from(t));
        }
        if pierwszy {
            cmd.insert("first".to_owned(), Value::Bool(true));
        }
        let odp = self.wyslij(&Value::Object(cmd))?;
        match odp.get("blad") {
            Some(Value::String(s)) => Ok(Some(s.clone())),
            _ => Ok(None),
        }
    }

    pub(crate) fn cdp_init(&mut self) -> Result<bool, BladSkryptu> {
        let odp = self.wyslij(&serde_json::json!({"op": "cdp_init"}))?;
        Ok(odp.get("dostepny").and_then(Value::as_bool) == Some(true))
    }

    pub(crate) fn cdp_shot(&mut self, path: &Path) -> Result<(), BladSkryptu> {
        let cmd = serde_json::json!({"op": "cdp_shot", "path": edytor::tekst_sciezki(path)});
        self.wyslij(&cmd)?;
        Ok(())
    }

    pub(crate) fn element_info(&mut self, selektor: &str) -> Result<Option<ElementInfo>, BladSkryptu> {
        let cmd = serde_json::json!({"op": "element_info", "selector": selektor});
        let odp = self.wyslij(&cmd)?;
        if odp.get("istnieje").and_then(Value::as_bool) != Some(true) {
            return Ok(None);
        }
        let box_ = match odp.get("box") {
            Some(Value::Object(m)) => {
                let x = m.get("x").and_then(Value::as_f64);
                let y = m.get("y").and_then(Value::as_f64);
                let w = m.get("width").and_then(Value::as_f64);
                let h = m.get("height").and_then(Value::as_f64);
                match (x, y, w, h) {
                    (Some(x), Some(y), Some(w), Some(h)) => Some((x, y, w, h)),
                    _ => None,
                }
            }
            _ => None,
        };
        let tekst = odp.get("tekst").and_then(Value::as_str).unwrap_or("").to_owned();
        Ok(Some(ElementInfo { box_, tekst }))
    }

    pub(crate) fn set_attr(&mut self, selektor: &str, attr: &str, wartosc: &str) -> Result<(), BladSkryptu> {
        let cmd = serde_json::json!({
            "op": "set_attr",
            "selector": selektor,
            "attr": attr,
            "value": wartosc,
        });
        self.wyslij(&cmd)?;
        Ok(())
    }

    pub(crate) fn nowy_kontekst(
        &mut self,
        szer: i64,
        wys: i64,
        skala: f64,
        timeout_ms: i64,
        video: Option<(&Path, i64, i64)>,
    ) -> Result<(), BladSkryptu> {
        let mut cmd = Map::new();
        cmd.insert("op".to_owned(), Value::String("new_context".to_owned()));
        cmd.insert("width".to_owned(), Value::from(szer));
        cmd.insert("height".to_owned(), Value::from(wys));
        cmd.insert("scale".to_owned(), f64_value(skala));
        cmd.insert("timeout".to_owned(), Value::from(timeout_ms));
        if let Some((dir, vw, vh)) = video {
            cmd.insert("video_dir".to_owned(), Value::String(edytor::tekst_sciezki(dir)));
            cmd.insert("vw".to_owned(), Value::from(vw));
            cmd.insert("vh".to_owned(), Value::from(vh));
        }
        self.wyslij(&Value::Object(cmd))?;
        self.ma_strone = true;
        Ok(())
    }

    pub(crate) fn zamknij_kontekst(&mut self) -> Result<Option<String>, BladSkryptu> {
        let odp = self.wyslij(&serde_json::json!({"op": "ctx_close"}))?;
        self.ma_strone = false;
        Ok(odp.get("path").and_then(Value::as_str).map(str::to_owned))
    }

    pub(crate) fn tytul(&mut self) -> Result<String, BladSkryptu> {
        let odp = self.wyslij(&serde_json::json!({"op": "page_title"}))?;
        Ok(odp.get("title").and_then(Value::as_str).unwrap_or("").to_owned())
    }

    pub(crate) fn url(&mut self) -> Result<String, BladSkryptu> {
        let odp = self.wyslij(&serde_json::json!({"op": "page_url"}))?;
        Ok(odp.get("url").and_then(Value::as_str).unwrap_or("").to_owned())
    }

    pub(crate) fn wait_load_state(&mut self, stan: &str, timeout: Option<i64>) -> Result<bool, BladSkryptu> {
        let cmd = serde_json::json!({"op": "wait_load", "state": stan, "timeout": timeout});
        let odp = self.wyslij(&cmd)?;
        Ok(odp.get("timeout").and_then(Value::as_bool) != Some(true))
    }

    pub(crate) fn loc_wait_visible(&mut self, selektor: &str, timeout_ms: i64) -> Result<bool, BladSkryptu> {
        let cmd = serde_json::json!({"op": "loc_wait", "selector": selektor, "timeout": timeout_ms});
        let odp = self.wyslij(&cmd)?;
        Ok(odp.get("found").and_then(Value::as_bool) == Some(true))
    }

    pub(crate) fn loc_count(&mut self, selektor: &str) -> Result<i64, BladSkryptu> {
        let cmd = serde_json::json!({"op": "loc_count", "selector": selektor});
        let odp = self.wyslij(&cmd)?;
        Ok(odp.get("count").and_then(Value::as_i64).unwrap_or(0))
    }

    pub(crate) fn loc_visible(&mut self, selektor: &str, idx: i64) -> Result<bool, BladSkryptu> {
        let cmd = serde_json::json!({"op": "loc_visible", "selector": selektor, "idx": idx});
        let odp = self.wyslij(&cmd)?;
        Ok(odp.get("visible").and_then(Value::as_bool) == Some(true))
    }

    fn box_z_odp(odp: &Value) -> Option<(f64, f64, f64, f64)> {
        let m = odp.get("box")?.as_object()?;
        Some((
            m.get("x")?.as_f64()?,
            m.get("y")?.as_f64()?,
            m.get("width")?.as_f64()?,
            m.get("height")?.as_f64()?,
        ))
    }

    pub(crate) fn loc_scroll_box(
        &mut self,
        selektor: &str,
        idx: i64,
    ) -> Result<Option<(f64, f64, f64, f64)>, BladSkryptu> {
        let cmd = serde_json::json!({"op": "loc_scroll_box", "selector": selektor, "idx": idx});
        let odp = self.wyslij(&cmd)?;
        Ok(Self::box_z_odp(&odp))
    }

    pub(crate) fn loc_scroll_if_needed(&mut self, selektor: &str, idx: i64) -> Result<(), BladSkryptu> {
        let cmd = serde_json::json!({"op": "loc_scroll_if_needed", "selector": selektor, "idx": idx});
        self.wyslij(&cmd)?;
        Ok(())
    }

    pub(crate) fn loc_box(&mut self, selektor: &str, idx: i64) -> Result<Option<(f64, f64, f64, f64)>, BladSkryptu> {
        let cmd = serde_json::json!({"op": "loc_box", "selector": selektor, "idx": idx});
        let odp = self.wyslij(&cmd)?;
        Ok(Self::box_z_odp(&odp))
    }

    pub(crate) fn loc_scroll_center(&mut self, selektor: &str, idx: i64) -> Result<(), BladSkryptu> {
        let cmd = serde_json::json!({"op": "loc_scroll_center", "selector": selektor, "idx": idx});
        self.wyslij(&cmd)?;
        Ok(())
    }

    pub(crate) fn loc_click(&mut self, selektor: &str, idx: i64) -> Result<(), BladSkryptu> {
        let cmd = serde_json::json!({"op": "loc_click", "selector": selektor, "idx": idx});
        self.wyslij(&cmd)?;
        Ok(())
    }

    pub(crate) fn loc_fill(&mut self, selektor: &str, idx: i64, tekst: &str) -> Result<(), BladSkryptu> {
        let cmd = serde_json::json!({"op": "loc_fill", "selector": selektor, "idx": idx, "tekst": tekst});
        self.wyslij(&cmd)?;
        Ok(())
    }

    pub(crate) fn loc_press(&mut self, selektor: &str, idx: i64, tekst: &str, delay: i64) -> Result<(), BladSkryptu> {
        let cmd =
            serde_json::json!({"op": "loc_press", "selector": selektor, "idx": idx, "tekst": tekst, "delay": delay});
        self.wyslij(&cmd)?;
        Ok(())
    }

    pub(crate) fn loc_select(&mut self, selektor: &str, idx: i64, label: &str) -> Result<(), BladSkryptu> {
        let cmd = serde_json::json!({"op": "loc_select", "selector": selektor, "idx": idx, "label": label});
        self.wyslij(&cmd)?;
        Ok(())
    }

    pub(crate) fn loc_options(&mut self, selektor: &str, idx: i64) -> Result<Vec<String>, BladSkryptu> {
        let cmd = serde_json::json!({"op": "loc_options", "selector": selektor, "idx": idx});
        let odp = self.wyslij(&cmd)?;
        Ok(odp
            .get("texts")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default())
    }

    pub(crate) fn mouse_move(&mut self, x: f64, y: f64, steps: Option<i64>) -> Result<(), BladSkryptu> {
        let cmd = serde_json::json!({"op": "mouse_move", "x": f64_value(x), "y": f64_value(y), "steps": steps});
        self.wyslij(&cmd)?;
        Ok(())
    }

    pub(crate) fn mouse_wheel(&mut self, dy: f64) -> Result<(), BladSkryptu> {
        let cmd = serde_json::json!({"op": "mouse_wheel", "dy": f64_value(dy)});
        self.wyslij(&cmd)?;
        Ok(())
    }

    pub(crate) fn bledy(&self) -> &[String] {
        &self.bledy
    }

    pub(crate) fn zasoby(&self) -> &[String] {
        &self.zasoby
    }

    pub(crate) fn zamknij(&mut self) {
        if self.zamknieta {
            return;
        }
        self.zamknieta = true;
        let _ = self.wyslij(&serde_json::json!({"op": "close"}));
        let start = Instant::now();
        loop {
            match self.dziecko.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if start.elapsed() < Duration::from_secs(5) => {
                    thread::sleep(Duration::from_millis(20));
                }
                _ => {
                    let _ = self.dziecko.kill();
                    let _ = self.dziecko.wait();
                    break;
                }
            }
        }
        if let Some(h) = self.czytnik_stderr.take() {
            let _ = h.join();
        }
    }
}

impl Drop for Przegladarka {
    fn drop(&mut self) {
        if !self.zamknieta {
            let _ = self.dziecko.kill();
            let _ = self.dziecko.wait();
            if let Some(h) = self.czytnik_stderr.take() {
                let _ = h.join();
            }
        }
    }
}
