//! Wspólny sterownik przeglądarki dla skryptów Wideografa: proces Node z Playwright (`narzedzia::NODE`),
//! protokół JSON-lines. Ten sam silnik co w `projekt.rs`, tu z pełnym zestawem operacji dla `html_wideo`
//! (nawigacja, czekanie, ocena JS, zrzuty PNG/JPEG/CDP, zdarzenia strony, viewport, czekanie ms).

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStderr, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use jarvo_rdzen::Blad;
use jarvo_rdzen::system;

use crate::bledy::{BladSkryptu, traceback};
use crate::edytor;
use crate::narzedzia;

const DRIVER_JS: &str = r##"
const readline = require('readline');
const fs = require('fs');
let chromium;
try { ({ chromium } = require('playwright')); } catch (e) { console.error(String(e && e.stack ? e.stack : e)); process.exit(1); }
(async () => {
  let browser = null, context = null, page = null, cdp = null, events = [];
  const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
  const send = (o) => { o.events = events; events = []; process.stdout.write(JSON.stringify(o) + '\n'); };
  const handle = async (cmd) => {
    try {
      if (cmd.op === 'init') {
        const opts = {};
        if (cmd.exe) opts.executablePath = cmd.exe;
        if (cmd.env) opts.env = cmd.env;
        if (cmd.args) opts.args = cmd.args;
        browser = await chromium.launch(opts);
        send({ ok: true });
      } else if (cmd.op === 'new_page') {
        context = await browser.newContext({ viewport: { width: cmd.width, height: cmd.height }, deviceScaleFactor: cmd.scale });
        page = await context.newPage();
        page.setDefaultTimeout(cmd.timeout);
        page.on('pageerror', (e) => events.push({ typ: 'pageerror', text: String(e && e.message !== undefined ? e.message : e) }));
        page.on('response', (r) => events.push({ typ: 'response', url: r.url(), status: r.status() }));
        page.on('requestfailed', (r) => events.push({ typ: 'requestfailed', url: r.url(), failure: r.failure() }));
        if (cmd.cdp) { try { cdp = await context.newCDPSession(page); } catch (e) { cdp = null; } }
        send({ ok: true, cdp: !!cdp });
      } else if (cmd.op === 'goto') {
        await page.goto(cmd.url, { waitUntil: cmd.wait_until || 'load' });
        send({ ok: true });
      } else if (cmd.op === 'wait_function') {
        try {
          await page.waitForFunction(cmd.expr, undefined, { timeout: cmd.timeout });
          send({ ok: true });
        } catch (e) {
          if (e && e.name === 'TimeoutError') send({ ok: false, timeout: true });
          else throw e;
        }
      } else if (cmd.op === 'evaluate') {
        const r = await page.evaluate(({ js, arg }) => {
          const fn = (0, eval)('(' + js + ')');
          return typeof fn === 'function' ? fn(arg) : fn;
        }, { js: cmd.js, arg: cmd.arg });
        send({ ok: true, result: r === undefined ? null : r });
      } else if (cmd.op === 'screenshot') {
        const opts = { path: cmd.path };
        if (cmd.omit_background) opts.omitBackground = true;
        if (cmd.type) opts.type = cmd.type;
        if (cmd.quality !== undefined && cmd.quality !== null) opts.quality = cmd.quality;
        if (cmd.selector) await page.locator(cmd.selector).first().screenshot(opts);
        else await page.screenshot(opts);
        send({ ok: true });
      } else if (cmd.op === 'screenshot_cdp') {
        if (!cdp) { send({ ok: true, unavailable: true }); return; }
        const res = await cdp.send('Page.captureScreenshot', { format: 'png', optimizeForSpeed: true });
        fs.writeFileSync(cmd.path, Buffer.from(res.data, 'base64'));
        send({ ok: true });
      } else if (cmd.op === 'set_viewport') {
        await page.setViewportSize({ width: cmd.width, height: cmd.height });
        send({ ok: true });
      } else if (cmd.op === 'wait_timeout') {
        await page.waitForTimeout(cmd.ms);
        send({ ok: true });
      } else if (cmd.op === 'close') {
        if (browser) await browser.close();
        browser = null; page = null; context = null; cdp = null;
        send({ ok: true });
        rl.close();
        process.exit(0);
      } else {
        send({ ok: false, error: 'nieznana operacja: ' + String(cmd.op) });
      }
    } catch (e) {
      send({ ok: false, error: String(e && e.message !== undefined ? e.message : e) });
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

pub(crate) struct Sesja {
    dziecko: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    stderr: Option<ChildStderr>,
    zamknieta: bool,
    /// Zdarzenia strony (pageerror, response, requestfailed) od ostatniego odczytu, w kolejności.
    pub zdarzenia: Vec<Value>,
    pub cdp: bool,
}

impl Sesja {
    pub(crate) fn uruchom(
        exe: &str,
        env: &HashMap<String, String>,
        args: &[String],
    ) -> Result<Self, BladSkryptu> {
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
        let stderr = dziecko.stderr.take();
        let mut sesja = Sesja {
            dziecko,
            stdin,
            stdout: BufReader::new(stdout),
            stderr,
            zamknieta: false,
            zdarzenia: Vec::new(),
            cdp: false,
        };
        let mut env_val = Map::new();
        for (k, v) in env {
            env_val.insert(k.clone(), Value::String(v.clone()));
        }
        let init = serde_json::json!({
            "op": "init",
            "exe": exe,
            "env": Value::Object(env_val),
            "args": args,
        });
        sesja.wyslij(&init)?;
        Ok(sesja)
    }

    fn wyslij_surowy(&mut self, cmd: &Value) -> Result<Value, BladSkryptu> {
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
            if let Some(arr) = v.get("events").and_then(Value::as_array) {
                self.zdarzenia.extend(arr.iter().cloned());
            }
            return Ok(v);
        }
    }

    fn wyslij(&mut self, cmd: &Value) -> Result<Value, BladSkryptu> {
        let v = self.wyslij_surowy(cmd)?;
        if v.get("ok").and_then(Value::as_bool) == Some(true) {
            return Ok(v);
        }
        let err = v
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("błąd przeglądarki")
            .to_owned();
        Err(traceback("Error", err))
    }

    pub(crate) fn nowa_strona(
        &mut self,
        width: i64,
        height: i64,
        scale: f64,
        timeout_ms: i64,
        cdp: bool,
    ) -> Result<(), BladSkryptu> {
        let v = self.wyslij(&serde_json::json!({
            "op": "new_page",
            "width": width,
            "height": height,
            "scale": scale,
            "timeout": timeout_ms,
            "cdp": cdp,
        }))?;
        self.cdp = v.get("cdp").and_then(Value::as_bool).unwrap_or(false);
        Ok(())
    }

    pub(crate) fn idz(&mut self, url: &str) -> Result<(), BladSkryptu> {
        self.wyslij(&serde_json::json!({"op": "goto", "url": url, "wait_until": "load"}))?;
        Ok(())
    }

    /// Czeka na wyrażenie JS; `false` = minął limit (jak PlaywrightTimeout w Pythonie).
    pub(crate) fn czekaj_funkcje(&mut self, expr: &str, timeout_ms: i64) -> Result<bool, BladSkryptu> {
        let v = self.wyslij_surowy(&serde_json::json!({
            "op": "wait_function",
            "expr": expr,
            "timeout": timeout_ms,
        }))?;
        if v.get("ok").and_then(Value::as_bool) == Some(true) {
            return Ok(true);
        }
        if v.get("timeout").and_then(Value::as_bool) == Some(true) {
            return Ok(false);
        }
        let err = v
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("błąd przeglądarki")
            .to_owned();
        Err(traceback("Error", err))
    }

    pub(crate) fn ocen(&mut self, js: &str, arg: Value) -> Result<Value, BladSkryptu> {
        let v = self.wyslij(&serde_json::json!({"op": "evaluate", "js": js, "arg": arg}))?;
        Ok(v.get("result").cloned().unwrap_or(Value::Null))
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn zrzut(
        &mut self,
        path: &Path,
        selector: Option<&str>,
        omit_background: bool,
        typ: Option<&str>,
        quality: Option<i64>,
    ) -> Result<(), BladSkryptu> {
        let mut cmd = Map::new();
        cmd.insert("op".to_owned(), Value::String("screenshot".to_owned()));
        cmd.insert("path".to_owned(), Value::String(edytor::tekst_sciezki(path)));
        if let Some(s) = selector {
            cmd.insert("selector".to_owned(), Value::String(s.to_owned()));
        }
        if omit_background {
            cmd.insert("omit_background".to_owned(), Value::Bool(true));
        }
        if let Some(t) = typ {
            cmd.insert("type".to_owned(), Value::String(t.to_owned()));
        }
        if let Some(q) = quality {
            cmd.insert("quality".to_owned(), Value::from(q));
        }
        self.wyslij(&Value::Object(cmd))?;
        Ok(())
    }

    /// Szybki zrzut CDP (`Page.captureScreenshot` z `optimizeForSpeed`); `false` = sesja CDP niedostępna.
    pub(crate) fn zrzut_cdp(&mut self, path: &Path) -> Result<bool, BladSkryptu> {
        let v = self.wyslij(&serde_json::json!({
            "op": "screenshot_cdp",
            "path": edytor::tekst_sciezki(path),
        }))?;
        Ok(v.get("unavailable").and_then(Value::as_bool) != Some(true))
    }

    pub(crate) fn ustaw_viewport(&mut self, width: i64, height: i64) -> Result<(), BladSkryptu> {
        self.wyslij(&serde_json::json!({"op": "set_viewport", "width": width, "height": height}))?;
        Ok(())
    }

    pub(crate) fn czekaj_ms(&mut self, ms: i64) -> Result<(), BladSkryptu> {
        self.wyslij(&serde_json::json!({"op": "wait_timeout", "ms": ms}))?;
        Ok(())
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

impl Drop for Sesja {
    fn drop(&mut self) {
        if !self.zamknieta {
            let _ = self.dziecko.kill();
            let _ = self.dziecko.wait();
        }
    }
}
