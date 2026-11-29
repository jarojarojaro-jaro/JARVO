#!/usr/bin/env node
/**
 * Zrzuty strony na wielu szerokościach + wykrywanie poziomego przewijania.
 *
 *   node screenshots.cjs <url> <outdir> [--widths 375,768,1440] [--full] [--montaz plik.jpg [--montaz-szer 1600]]
 *
 * Używa playwright-core z Google Chrome z CHROME_PATH (Chrome z systemu, jarvo/chrome.py), w obrazie
 * Hermesa zapasowo z /etc/hermes/agent-browser-executable-path.
 * Wynik: <outdir>/<szerokość>.png + <outdir>/screenshots.json; z --montaz także wszystkie zrzuty obok siebie
 * w jednym JPEG o szerokości --montaz-szer (jedno wywołanie wzroku zamiast kilku; szybki_audyt.py bez Pillow).
 */
const fs = require('fs');
const path = require('path');
const { chromium } = require('playwright-core');

function arg(name, def) {
  const i = process.argv.indexOf(name);
  return i > -1 ? process.argv[i + 1] : def;
}

function browserPath() {
  if (process.env.CHROME_PATH && fs.existsSync(process.env.CHROME_PATH)) return process.env.CHROME_PATH;
  const f = '/etc/hermes/agent-browser-executable-path';
  if (fs.existsSync(f)) return fs.readFileSync(f, 'utf8').trim();
  throw new Error(process.env.JARVO_CHROME_BRAK || 'Brak Google Chrome: zainstaluj go ze strony https://www.google.com/chrome.');
}

// --no-sandbox tylko tam, gdzie piaskownica Chromium nie ruszy (jak audit.py i Hermes): Linux jako root, w kontenerze
// albo z zakazem przestrzeni nazw użytkownika bez profilu AppArmor (Ubuntu 23.10+). Windows i macOS: z piaskownicą.
function argsPiaskownicy() {
  if (process.platform !== 'linux') return [];
  const czytaj = (p) => { try { return fs.readFileSync(p, 'utf8'); } catch { return ''; } };
  const bez = (process.getuid && process.getuid() === 0) || fs.existsSync('/.dockerenv')
    || czytaj('/proc/1/cgroup').includes('docker')
    || czytaj('/proc/sys/kernel/apparmor_restrict_unprivileged_userns').trim() === '1';
  return bez ? ['--no-sandbox'] : [];
}

(async () => {
  const [url, outdir] = process.argv.slice(2).filter((a) => !a.startsWith('--'));
  if (!url || !outdir) {
    console.error('Użycie: node screenshots.cjs <url> <outdir> [--widths 375,768,1440] [--full] [--montaz plik.jpg]');
    process.exit(2);
  }
  const widths = arg('--widths', '375,768,1440').split(',').map(Number);
  const full = process.argv.includes('--full');
  fs.mkdirSync(outdir, { recursive: true });
  const browser = await chromium.launch({ executablePath: browserPath(), args: argsPiaskownicy() });
  const report = { url, results: [] };
  try {
    for (const width of widths) {
      const page = await browser.newPage({ viewport: { width, height: width < 800 ? 812 : 900 }, deviceScaleFactor: 1 });
      const t0 = Date.now();
      const resp = await page.goto(url, { waitUntil: 'networkidle', timeout: 60000 });
      const metrics = await page.evaluate(() => ({
        scrollWidth: document.documentElement.scrollWidth,
        innerWidth: window.innerWidth,
        title: document.title,
        overflowing: [...document.querySelectorAll('body *')]
          .filter((el) => el.getBoundingClientRect().right > window.innerWidth + 1)
          .slice(0, 10)
          .map((el) => el.tagName.toLowerCase() + (el.id ? '#' + el.id : '') + (el.className && typeof el.className === 'string' ? '.' + el.className.trim().split(/\s+/).slice(0, 2).join('.') : '')),
      }));
      const file = path.join(outdir, `${width}.png`);
      await page.screenshot({ path: file, fullPage: full });
      report.results.push({
        width, file, status: resp ? resp.status() : null, load_ms: Date.now() - t0,
        horizontal_scroll: metrics.scrollWidth > metrics.innerWidth + 1,
        scroll_width: metrics.scrollWidth, overflowing_elements: metrics.overflowing, title: metrics.title,
      });
      await page.close();
    }
    const montaz = arg('--montaz');
    if (montaz) {
      const szer = Number(arg('--montaz-szer', '1600'));
      const page = await browser.newPage({ viewport: { width: szer, height: 800 }, deviceScaleFactor: 1 });
      const imgs = report.results
        .map((r) => `<img src="data:image/png;base64,${fs.readFileSync(r.file).toString('base64')}">`).join('');
      await page.setContent(`<body style="margin:0;background:#999"><div id="m" style="display:flex;gap:12px;width:max-content;background:#999">${imgs}</div></body>`);
      await page.evaluate(async (s) => {
        const im = [...document.images];
        await Promise.all(im.map((i) => i.decode()));
        const h = Math.round((s - 12 * (im.length - 1)) / im.reduce((a, i) => a + i.naturalWidth / i.naturalHeight, 0));
        im.forEach((i) => { i.style.height = `${h}px`; });
      }, szer);
      await (await page.$('#m')).screenshot({ path: montaz, type: 'jpeg', quality: 80 });
      await page.close();
    }
  } finally {
    await browser.close();
  }
  fs.writeFileSync(path.join(outdir, 'screenshots.json'), JSON.stringify(report, null, 1));
  const bad = report.results.filter((r) => r.horizontal_scroll).map((r) => r.width);
  console.log(JSON.stringify({ ok: bad.length === 0, horizontal_scroll_at: bad, outdir }, null, 1));
})().catch((e) => { console.error(e.message); process.exit(1); });
