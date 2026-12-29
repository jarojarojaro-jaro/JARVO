// Dzień JARO. Pełny przebieg wykonuje po jednej rozmowie próbnej na profil i język.
import http from 'node:http';
import https from 'node:https';
import { once } from 'node:events';
import { createRequire } from 'node:module';
import { execFileSync } from 'node:child_process';
import { mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { sprawdz } from './odbior.mjs';
import { join } from 'node:path';
import { homedir } from 'node:os';
import { setTimeout as pauza } from 'node:timers/promises';
import { json } from 'node:stream/consumers';

const env = process.env;
const { chromium } = createRequire(import.meta.url)(env.PLAYWRIGHT_MODULE || 'playwright');
const panel = new URL(process.argv[2]);
if (!['https:', 'http:'].includes(panel.protocol) || panel.username || panel.password || !/^\/(jarvo\/?)?$/.test(panel.pathname)) {
  throw Error('Podaj adres panelu bez danych logowania. Use the panel URL without credentials.');
}
const api = '/api/plugins/jarvo-hq';
const android = env.PROBA_CDP;
const katalog = join(homedir(), '.cache/operator-proby/w322-proba-dnia', String(Date.now()));
mkdirSync(katalog, { recursive: true, mode: 0o700 });
const plik = join(katalog, 'wynik.json');
const lokalna = env.JARVO_PROBA_MODELU === 'atrapa';
if (lokalna && !['127.0.0.1', 'localhost', '[::1]'].includes(panel.hostname)) {
  throw Error('Tryb testowego dostawcy wymaga lokalnej instalacji. A test provider requires a local installation.');
}
function wersjaInstalacji() {
  if (!env.JARVO_PROBA_INSTALACJA) return null;
  const sha = readFileSync(join(env.JARVO_PROBA_INSTALACJA, '.jarvo-wersja'), 'utf8').trim();
  if (!/^[0-9a-f]{40}$/.test(sha)) throw Error('Błędny identyfikator instalacji. Invalid installation ID.');
  return sha;
}
const wynik = { od: new Date(), sha: wersjaInstalacji(), dostawca: lokalna ? 'atrapa' : 'chmura', profile: [] };
const zapisz = () => writeFileSync(plik, JSON.stringify(wynik, null, 2), { mode: 0o600 });
const droga = url => new URL(url).pathname.replace(/wp?_[0-9a-f]{21}/g, ':id').replace(/\/strumien\/[^/]+\//, '/strumien/:klient/');
const ms = Math.round;
const pytania = {
  pl: 'Ile to jest 17 razy 23? Pokaż krótko, jak to policzyć w pamięci. Dwa zdania, bez narzędzi.',
  en: 'What is 17 times 23? Briefly show how to do it mentally. Two sentences, no tools.',
};

// Przeglądarka zachowuje swoją pamięć HTTP (route() Playwrighta by ją wyłączyło).
// Do panelu idą GET. Jedyny POST składamy od zera, dopiero po wysłaniu z formularza.
async function bramka(profil) {
  const klient = panel.protocol === 'https:' ? https : http;
  const strumienie = new Map();
  let naglowki, wysylka, uzbrojona = false;
  const rozmowa = profil.rozmowa = {};
  const wywolaj = (metoda, sciezka, body) => fetch(panel.origin + api + sciezka, {
    method: metoda, headers: naglowki, body, redirect: 'error', signal: AbortSignal.timeout(60000),
  });
  async function wyslij(req, res) {
    uzbrojona = false;
    const d = await json(req);
    if (!d.proba || d.koordynator !== 'jarvo' || d.czat || d.model || d.wiadomosc?.tekst !== pytania[profil.jezyk]
        || !d.wiadomosc.klucz || d.wiadomosc.obrazy?.length || d.wiadomosc.zalaczniki?.length || d.wiadomosc.adresaci) {
      throw Error('Nieprawidłowy adresat lub treść próby');
    }
    naglowki = { 'X-Jarvo-Request': '1', 'Content-Type': 'application/json', Origin: panel.origin,
      Referer: panel.origin + '/jarvo', 'Sec-Fetch-Site': 'same-origin' };
    if (req.headers['x-hermes-session-token']) naglowki['X-Hermes-Session-Token'] = req.headers['x-hermes-session-token'];
    const r = await wywolaj('POST', '/rozmowy', JSON.stringify({ tytul: 'Próba dnia', koordynator: 'jarvo', proba: true,
      wiadomosc: { tekst: d.wiadomosc.tekst, klucz: d.wiadomosc.klucz } }));
    rozmowa.post = r.status;
    const body = await r.text();
    if (r.ok) {
      const { watek } = JSON.parse(body);
      if (!/^wp_[0-9a-f]{21}$/.test(watek.id)) throw Error('Brak identyfikatora rozmowy próbnej');
      rozmowa.id = watek.id;
      zapisz();
    }
    res.writeHead(r.status, { 'content-type': 'application/json' }).end(body);
  }
  // POST zmiany subskrypcji zostaje tutaj. Ten sam strumień wznawiamy przez
  // GET z parametrami watki i od. Do karty przekazujemy tylko pełne ramki serwera.
  function sse(url, headers, res) {
    const id = url.searchParams.get('klient');
    let polaczenie, powitanie = false;
    const otworz = watki => {
      polaczenie?.destroy();
      if (watki) url.searchParams.set('watki', watki.join(','));
      const q = polaczenie = klient.get(url, { headers: { ...headers, 'accept-encoding': 'identity' } }, r => {
        if (q !== polaczenie) return r.destroy();
        if (!res.headersSent) { res.writeHead(r.statusCode, r.headers); res.flushHeaders(); }
        if (r.statusCode !== 200) return r.pipe(res);
        let bufor = '';
        r.setEncoding('utf8');
        r.on('data', czesc => {
          if (q !== polaczenie) return;
          bufor += czesc;
          const koniec = bufor.lastIndexOf('\n\n');
          if (koniec < 0) return;
          const ramki = bufor.slice(0, koniec + 2);
          bufor = bufor.slice(koniec + 2);
          for (const [, zdarzenie] of ramki.matchAll(/^event: *(przebieg\.(?:krokd?|delta|stan))$/gm)) {
            profil.zdarzenia[zdarzenie] = (profil.zdarzenia[zdarzenie] || 0) + 1;
          }
          for (const [, kursor] of ramki.matchAll(/^id: *([^\r\n]+)/gm)) url.searchParams.set('od', kursor);
          // Zmiana listy w otwartym połączeniu nie jest ponownym wejściem
          // do panelu. Kolejne hello wyzwalałoby drugi GET całej Osi floty.
          if (powitanie && ramki.includes('event: hello\n')) {
            res.write(ramki.replace(/^(?:id: [^\n]+\n)?event: hello\ndata: [^\n]+\n\n/m, ''));
          } else {
            if (ramki.includes('event: hello\n')) powitanie = true;
            res.write(ramki);
          }
        });
        r.on('end', () => { if (q === polaczenie) res.end(); });
        r.on('error', () => { if (q === polaczenie) res.destroy(); });
      });
      q.on('error', () => { if (q === polaczenie) res.destroy(); });
    };
    strumienie.set(id, otworz);
    res.on('close', () => {
      if (strumienie.get(id) === otworz) strumienie.delete(id);
      polaczenie.destroy();
    });
    otworz();
  }
  async function obsluz(req, res) {
    const url = new URL(req.url, panel.origin);
    if (url.origin !== panel.origin || req.headers.host !== new URL(adres).host || !req.url.startsWith('/')) {
      return res.writeHead(403).end();
    }
    if (req.method !== 'GET') {
      if (req.method === 'POST' && req.headers.origin === adres && req.headers['x-jarvo-request'] === '1') {
        if (uzbrojona && !wysylka && req.url === api + '/rozmowy') return wysylka = wyslij(req, res);
        const sub = url.pathname.match(/^\/api\/plugins\/jarvo-hq\/strumien\/([^/]+)\/subskrypcje$/);
        if (sub) {
          const { watki } = await json(req);
          strumienie.get(sub[1])?.(watki);
          profil.zmianySSE++;
          return res.writeHead(204).end();
        }
      }
      req.resume();
      const sciezka = droga(url);
      profil.zablokowane.push(`${req.method} ${sciezka}`);
      // Automatyczne potwierdzenia, szkice i rozgrzewanie procesów nie opuszczają próby.
      const tlo = req.method === 'POST' && /\/(przeczytane|gotowosc|szkic|reakcja|obejrzane|brief|przygotuj)$/.test(sciezka);
      return res.writeHead(tlo ? 204 : 403).end();
    }
    const headers = { ...req.headers, host: panel.host };
    if (headers.origin) headers.origin = panel.origin;
    if (headers.referer) headers.referer = panel.origin + '/jarvo';
    if (url.pathname === api + '/strumien') return sse(url, headers, res);
    const q = klient.get(url, { headers }, r => {
      if (url.pathname.includes('/zasoby/')) profil.cacheControl[r.headers['cache-control'] || '?'] = true;
      res.writeHead(r.statusCode, r.headers);
      r.on('error', () => res.destroy());
      r.pipe(res);
    });
    q.on('error', () => res.destroy());
    res.on('close', () => q.destroy());
  }
  const s = http.createServer((req, res) => obsluz(req, res).catch(e => {
    profil.bladBramki = e.message;
    if (!res.headersSent) res.writeHead(502);
    res.end();
  }));
  s.listen(0, '127.0.0.1');
  await once(s, 'listening');
  const port = `tcp:${s.address().port}`, adres = `http://127.0.0.1:${s.address().port}`;
  if (android) execFileSync('adb', ['reverse', port, port]);
  return {
    adres, uzbroj() { uzbrojona = true; },
    async stan() {
      const r = await wywolaj('GET', `/rozmowy/${rozmowa.id}`);
      if (!r.ok) throw Error(`GET ${r.status}`);
      const { watek } = await r.json();
      return { aktywne: watek.przebiegi_aktywne.length, stan: watek.status };
    },
    async sprzataj() {
      uzbrojona = false;
      await wysylka;
      if (!rozmowa.id || rozmowa.usunieta) return;
      const sciezka = `/rozmowy/${rozmowa.id}`;
      // Po błędzie przeglądarki nie usuwaj jeszcze pracującej rozmowy.
      const koniec = Date.now() + 120000;
      while ((await this.stan()).aktywne) {
        if (Date.now() > koniec) throw Error('Rozmowa nadal pracuje');
        await pauza(3000);
      }
      const r = await wywolaj('DELETE', sciezka);
      rozmowa.delete = r.status;
      const po = await wywolaj('GET', sciezka);
      rozmowa.po = po.status;
      rozmowa.usunieta = r.ok && po.status === 404;
      zapisz();
      if (!rozmowa.usunieta) throw Error(`DELETE ${r.status}, GET ${po.status}`);
    },
    zamknij() {
      s.close(); s.closeAllConnections();
      if (android) execFileSync('adb', ['reverse', '--remove', port]);
    },
  };
}

// Obserwacja w zegarze dokumentu. Widoczność obejmuje obcięcie przez przewijany
// panel, przesłonięcie oknem i rozmowy zachowane przez React poza ekranem.
function obserwuj({ telefon, jezyk }) {
  if (self !== top || location.pathname !== '/jarvo') return;
  localStorage.setItem('hermes-locale', jezyk);
  const p = window.probaDnia = { dlugie: [], zmiany: [], start: 0 };
  new PerformanceObserver(l => {
    for (const e of l.getEntries()) if (e.duration > 50) p.dlugie.push([e.startTime, e.duration]);
  }).observe({ type: 'longtask', buffered: true });
  new PerformanceObserver(l => {
    for (const e of l.getEntries()) if (!e.hadRecentInput) p.zmiany.push([e.startTime, e.value]);
  }).observe({ type: 'layout-shift', buffered: true });
  for (const typ of ['pointerdown', 'keydown', 'change']) addEventListener(typ, e => {
    if (typ !== 'change' || e.target.type === 'file') p.start = e.timeStamp;
  }, true);
  p.widac = el => {
    if (!el?.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return false;
    const r = el.getBoundingClientRect();
    const x = (Math.max(0, r.left) + Math.min(innerWidth, r.right)) / 2;
    const y = (Math.max(0, r.top) + Math.min(innerHeight, r.bottom)) / 2;
    return el.contains(document.elementFromPoint(x, y));
  };
  p.widoczny = s => [...document.querySelectorAll(s)].find(p.widac);
  p.os = () => p.widoczny('.j-watek-s');
  p.wiadomosc = () => p.os()?.querySelector('.j-msg, .j-msg-auto, .j-os-pusto, .j-msg-sys, .j-po');
  function wejscie() {
    if (document.documentElement?.hasAttribute('data-jarvo-gotowe')) {
      if (!p.tresc && p.widoczny('.j-witaj, .j-gora-rozm h1, .j-msg, .j-os-pusto')) p.tresc = performance.now();
      if (p.tresc && p.widoczny('.j-komp-pole:enabled') && (telefon ? p.widoczny('.j-menu-btn') : p.wiadomosc())) {
        p.gotowe = performance.now();
        return;
      }
    }
    if (performance.now() < 30000) requestAnimationFrame(wejscie);
  }
  requestAnimationFrame(wejscie);
  p.sledz = () => {
    const odp = p.odp = { rozmiary: [] };
    let wyslano;
    function klatka() {
      const t = Math.round(performance.now() - wyslano);
      if (location.hash.startsWith('#/r/wp_')) {
        const tekst = p.widoczny('.j-msg-ag > .j-msg-t');
        const praca = p.widoczny('.j-zywo, .j-pisze, .j-msg-stan.is-kolejka');
        const mysl = p.widoczny('.is-mysl .j-kroki-kom');
        const krok = p.widoczny('.j-kroki-b, .j-kroki-l li:not(.is-mysl)');
        if (praca || tekst || mysl || krok) {
          odp.zycie ??= t;
          odp.sygnal ??= (praca || tekst || mysl || krok).classList[0];
        }
        if (mysl?.textContent.trim()) odp.mysl ??= t;
        if (krok) odp.krok ??= t;
        if (tekst?.textContent.trim()) {
          const n = tekst.textContent.length;
          if (n > (odp.rozmiary.at(-1)?.[1] || 0)) odp.rozmiary.push([t, n]);
          if (!praca && !tekst.closest('.is-zywy')) {
            odp.koniec = t;
            odp.poprawna = /\b391\b/.test(tekst.textContent);
            return;
          }
        }
        if (p.widoczny('.j-blad-p, .j-blad-tury')) { odp.blad = true; return; }
      }
      if (t < 120000) requestAnimationFrame(klatka);
    }
    document.querySelector('.j-start .j-wyslij').addEventListener('pointerdown', e => {
      wyslano = e.timeStamp;
      requestAnimationFrame(klatka);
    }, { once: true });
  };
}

function cls(zmiany) {
  let poczatek, ostatnia, suma = 0, najwiecej = 0;
  for (const [t, v] of zmiany) {
    if (ostatnia == null || t - ostatnia >= 1000 || t - poczatek >= 5000) { poczatek = t; suma = 0; }
    ostatnia = t;
    najwiecej = Math.max(najwiecej, suma += v);
  }
  return +najwiecej.toFixed(5);
}

async function przebieg(browser, szerokosc, jezyk) {
  const telefon = szerokosc === 390;
  const profil = { szerokosc, jezyk, kroki: [], zdarzenia: {}, zmianySSE: 0, zablokowane: [], cacheControl: {} };
  wynik.profile.push(profil);
  const brama = await bramka(profil);
  const kontekst = android ? browser.contexts()[0] : await browser.newContext({
    viewport: { width: szerokosc, height: telefon ? 844 : 768 }, isMobile: telefon, hasTouch: telefon,
    locale: jezyk === 'pl' ? 'pl-PL' : 'en-US',
  });
  const page = await kontekst.newPage();
  const cdp = await kontekst.newCDPSession(page);
  page.setDefaultTimeout(10000);
  await page.addInitScript(obserwuj, { telefon, jezyk });
  let krok;
  const bledy = [], siec = [];
  page.on('console', m => { if (m.type() === 'error') bledy.push(m.text().split('?')[0].slice(0, 170)); });
  page.on('pageerror', e => bledy.push(e.name + ': ' + e.message.split('?')[0].slice(0, 170)));
  page.on('requestfailed', r => siec.push(`${r.method()} ${droga(r.url())} ${r.failure().errorText}`));
  page.on('response', r => {
    if (r.status() >= 400) siec.push(`${r.status()} ${droga(r.url())}`);
  });
  const el = s => page.locator(s).first();
  const klik = async cel => {
    const l = typeof cel === 'string' ? el(cel) : cel;
    if (android) {
      await l.click({ trial: true });
      const { x, y, width, height } = await l.boundingBox();
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x: x + width / 2, y: y + height / 2 }] });
      await cdp.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    } else if (telefon) await l.tap();
    else await l.click();
  };
  const czekaj = async (fn, arg, timeout = 10000) => {
    const uchwyt = await page.waitForFunction(fn, arg, { timeout });
    try { return await uchwyt.jsonValue(); } finally { await uchwyt.dispose(); }
  };
  const widac = s => czekaj(s => !!probaDnia.widoczny(s), s);
  const klatka = () => page.evaluate(() => new Promise(ok => requestAnimationFrame(() => ok(performance.now()))));
  const menu = async () => {
    if (telefon && !(await el('.j-uklad.is-wysuniety').count())) {
      await klik('.j-menu-btn:visible');
      await widac('.j-uklad.is-wysuniety .j-pisz');
      await pauza(300);
    }
  };
  const etykieta = (pl, en) => jezyk === 'pl' ? pl : en;
  const start = () => page.evaluate(() => { probaDnia.start = performance.now(); });
  async function mierz(nazwa, prog, fn, wejscie = false) {
    krok = { nazwa, prog };
    profil.kroki.push(krok);
    const od = performance.now();
    try {
      if (!wejscie) await start();
      await fn();
      const koniec = await klatka();
      krok.ms ??= ms(koniec - await page.evaluate(() => probaDnia.start));
    } catch (e) {
      krok.blad = e.message.split('\n')[0].slice(0, 180);
      krok.czekano = ms(performance.now() - od);
      krok.widok ??= etykieta('Nie potwierdzono treści', 'Content not confirmed');
    }
    await pauza(650);
    const dane = await page.evaluate(() => {
      const p = window.probaDnia;
      if (!p) return null;
      const zasoby = performance.getEntriesByType('resource').slice(p.liczba || 0);
      p.liczba = (p.liczba || 0) + zasoby.length;
      const api = zasoby.filter(e => /\/(graph|opcje|limity|os|teraz|aktualizacje|licznik)(\?|$)/.test(e.name)).map(e => ({
        sciezka: new URL(e.name).pathname.split('/').pop(), ms: Math.round(e.duration), bajty: e.transferSize,
      }));
      return { dlugie: p.dlugie.splice(0), zmiany: p.zmiany.splice(0), api, jezyk: document.querySelector('.jarvo-app')?.lang };
    });
    krok.api = dane?.api || [];
    krok.dlugie = dane?.dlugie.map(([t, d]) => [Math.round(t), Math.round(d)]) || [];
    krok.cls = cls(dane?.zmiany || []);
    krok.konsola = bledy.splice(0);
    krok.siec = siec.splice(0);
    krok.ok = !krok.blad && !krok.konsola.length && dane?.jezyk === jezyk && (!prog || krok.ms <= prog);
    if (dane?.jezyk !== jezyk) krok.blad = `lang: ${dane?.jezyk || '?'}`;
    zapisz();
    if (lokalna && !krok.ok) {
      await page.screenshot({ path: join(katalog, `${szerokosc}-${jezyk}-${profil.kroki.length}.png`) });
    }
    console.log(profil.szerokosc, jezyk, nazwa, krok.ms ?? '?', krok.ok ? 'OK' : 'FAIL', krok.widok, krok.blad || '');
  }
  async function wejdz(cieple) {
    if (cieple) await page.goto('about:blank');
    await mierz(cieple ? 'Powrót' : 'Zimne wejście', cieple ? 1000 : 2000, async () => {
      await page.goto(brama.adres + '/jarvo', { waitUntil: 'commit', timeout: 30000 });
      await czekaj(() => !!window.probaDnia?.gotowe, null, 30000);
      const d = await page.evaluate(() => ({
        px: innerWidth, dotyk: navigator.maxTouchPoints, ms: Math.round(probaDnia.gotowe), tresc: Math.round(probaDnia.tresc),
        fcp: Math.round(performance.getEntriesByName('first-contentful-paint')[0]?.startTime),
        ekran: probaDnia.os() ? 'rozmowa' : 'start',
      }));
      Object.assign(krok, d);
      if (android) profil.szerokosc = d.px;
      krok.widok = `${d.ekran}, ${etykieta('pole aktywne, treść', 'input ready, content')} ${d.tresc} ms`;
      if ((!android && d.px !== szerokosc) || (telefon && !d.dotyk)) krok.blad = `viewport ${d.px}, touch ${d.dotyk}`;
      // Nie doliczamy do wejścia czasu na odczyt pakietów dociąganych w tle.
      await pauza(1200);
      krok.zasoby = await page.evaluate(() => performance.getEntriesByType('resource').map(e => ({
        url: new URL(e.name).pathname.replace(/wp?_[0-9a-f]{21}/g, ':id'), od: Math.round(e.startTime),
        ms: Math.round(e.duration), bajty: e.transferSize,
      })));
    }, true);
  }
  async function rozmowca(id, nazwa) {
    await mierz(nazwa, 500, async () => {
      await menu();
      id ??= await el('.j-rozm[data-rozmowca^="f:"]:not([data-rozmowca="f:jarvo"])').getAttribute('data-rozmowca');
      await klik(`.j-rozm[data-rozmowca="${id}"]`);
      await czekaj(id => {
        const pasek = document.querySelector('.j-pasek');
        const zaslania = pasek && getComputedStyle(pasek).position === 'absolute'
          && getComputedStyle(pasek).visibility !== 'hidden' && pasek.getBoundingClientRect().right > 0;
        return !zaslania && location.hash === `#/o/${id}` && !!probaDnia.wiadomosc()
          && !!probaDnia.widoczny('.j-komp-pole:enabled');
      }, id);
      krok.widok = await page.evaluate(() => `${document.querySelector('.j-gora-t').innerText}, ${document.querySelector('.j-sygn').innerText}, ${probaDnia.os().querySelectorAll('.j-msg').length} msg`);
    });
  }
  async function wybierak(nazwa, przycisk, gotowe) {
    await mierz(nazwa, 300, async () => {
      // Zaczynamy przed dotknięciem. Pojedynczy odczyt po pokazaniu listy przegapiłby nawet kilka klatek ładowania.
      await el(przycisk).evaluate((el, selektor) => {
        const pasek = el.closest('.j-komp-pasek');
        let ladowanie = false, pusty = false;
        const obserwator = new MutationObserver(() => {
          const okno = pasek.querySelector('.j-wys');
          if (!okno) return;
          if (/Wczytuję…|Loading…/.test(okno.textContent)) ladowanie = true;
          if (!okno.querySelector(selektor)) pusty = true;
        });
        obserwator.observe(pasek, { childList: true, subtree: true, characterData: true });
        probaDnia.wybierak = () => {
          obserwator.disconnect();
          return { ladowanie, pusty };
        };
      }, gotowe);
      try {
        await klik(przycisk);
        await widac(gotowe);
        krok.widok = await el('.j-wys .j-wys-t').innerText();
      } finally {
        const stan = await page.evaluate(() => probaDnia.wybierak());
        Object.assign(krok, stan);
        if (stan.ladowanie) krok.blad = etykieta('Mignęło „Wczytuję…”', '“Loading…” flashed');
        else if (stan.pusty) krok.blad = etykieta('Okno otwarte bez listy', 'Dialog opened without choices');
      }
    });
  }
  async function oknaRozmowy() {
    await wybierak('Wysiłek myślenia', '.j-pig-w .j-pig.is-zb:not(.is-fast):visible', '.j-ww-zegar');
    await page.keyboard.press('Escape');
    await el('.j-wys.is-wysilek').waitFor({ state: 'detached' });
    await wybierak('Model w rozmowie', '.j-pig-w .j-pig:first-child:visible', '.j-wm .j-wm-g');
    await page.keyboard.press('Escape');
    await el('.j-wys.is-model').waitFor({ state: 'detached' });
  }
  async function przewin(nazwa, selektor) {
    await mierz(`Przewijanie: ${nazwa}`, null, async () => {
      const lista = el(selektor);
      const d = await lista.evaluate(x => {
        const r = x.getBoundingClientRect();
        return { x: Math.round(r.x + r.width / 2), y: Math.round(r.y + r.height * .73),
          przed: x.scrollTop, zakres: x.scrollHeight - x.clientHeight, ile: Math.round(r.height * .42) };
      });
      if (d.zakres <= 1) {
        krok.widok = etykieta('Całość mieści się na ekranie', 'Fits the screen');
        krok.zakres = 0;
        return;
      }
      if (!telefon) await page.mouse.move(d.x, d.y);
      await start();
      if (telefon) {
        const dotyk = (type, y) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints: y ? [{ x: d.x, y }] : [] });
        await dotyk('touchStart', d.y);
        for (let i = 1; i <= 8; i++) { await pauza(30); await dotyk('touchMove', d.y - d.ile * i / 8); }
        await dotyk('touchEnd');
      } else await page.mouse.wheel(0, d.ile);
      await pauza(450);
      const koniec = await klatka();
      const pomiar = await lista.evaluate((x, doT) => ({
        po: x.scrollTop, ms: Math.round(doT - probaDnia.start),
        zaciecia: probaDnia.dlugie.filter(([od, czas]) => od < doT && od + czas > probaDnia.start).map(([, n]) => Math.round(n)),
      }), koniec);
      Object.assign(krok, pomiar);
      krok.widok = `${ms(d.przed)} → ${ms(krok.po)} px, >50 ms: ${krok.zaciecia.length}`;
      if (krok.po === d.przed) krok.blad = etykieta('Brak ruchu', 'No movement');
      else if (krok.zaciecia.length) krok.blad = etykieta('Przycięcie podczas przewijania', 'Long task during scrolling');
    });
  }
  async function machniecie(kierunek, przerwa = 1650) {
    const { x, y, dy } = await page.evaluate(k => {
      const os = probaDnia.os(), r = os.getBoundingClientRect();
      // Od dołu: dymki wstawione nad ekranem nie powiększają drogi.
      const odDolu = () => os.scrollHeight - os.scrollTop;
      const przed = odDolu(), ruch = [];
      let po = przed;
      const zapisz = () => {
        const teraz = odDolu();
        if ((teraz - po) * k > 0) ruch.push(performance.now() - probaDnia.start);
        po = teraz;
      };
      os.addEventListener('scroll', zapisz);
      probaDnia.pomiar = () => {
        os.removeEventListener('scroll', zapisz);
        const klatki = ruch.filter(t => t >= 0 && t < 1200);
        let postoj = 0, ostatnia = 0;
        for (const t of klatki) { postoj = Math.max(postoj, t - ostatnia); ostatnia = t; }
        return { klatki: klatki.length, postoj: Math.round(postoj), droga: Math.round((po - przed) * k),
          poczatek: os.scrollTop <= 1 && !os.querySelector('.j-wczesniej') };
      };
      return { x: r.x + r.width / 2, y: r.y + r.height * (k > 0 ? .18 : .82), dy: k * Math.min(400, r.height * .65) };
    }, kierunek);
    // Palec nie czeka na potwierdzenie poprzedniego ruchu przez panel.
    // Stałe odstępy w zegarze gestu: opóźnienie pojedynczego pakietu CDP nie zmienia prędkości wyrzutu.
    const start = Date.now();
    let nr = 0;
    const dotyk = (type, touchPoints) => cdp.send('Input.dispatchTouchEvent', { type, touchPoints, timestamp: (start + 15 * nr++) / 1000 });
    const gest = [dotyk('touchStart', [{ x, y }])];
    for (let i = 1; i <= 8; i++) {
      await pauza(15);
      gest.push(dotyk('touchMove', [{ x, y: y + dy * i / 8 }]));
    }
    await pauza(15);
    await Promise.all([...gest, dotyk('touchEnd', [])]);
    await pauza(przerwa);
    return page.evaluate(() => probaDnia.pomiar());
  }
  async function historia() {
    await mierz(etykieta('Machnięcia do starszych wiadomości', 'Flicks towards older messages'), null, async () => {
      const seria = krok.machniecia = [], dol = krok.powrot = [];
      const od = performance.now();
      if (!android) await cdp.send('Emulation.setCPUThrottlingRate', { rate: 4 });
      try {
        for (let i = 0; i < 6; i++) {
          // Cztery osobne gesty i para z sumującym się rozpędem. Dłuższy odpoczynek
          // po parze pozwala zmierzyć ruch powrotny od zera.
          const rozpedzony = i === 5;
          const ruch = await machniecie(1, i === 4 ? 1100 : rozpedzony ? 2400 : 1650);
          ruch.rozpedzony = rozpedzony;
          seria.push(ruch);
          if (ruch.poczatek) break;
        }
        for (let i = 0; i < 3; i++) dol.push(await machniecie(-1));
      } finally {
        if (!android) await cdp.send('Emulation.setCPUThrottlingRate', { rate: 1 });
      }
      krok.ms = ms(performance.now() - od);
      const mediana = pole => dol.map(r => r[pole]).sort((a, b) => a - b)[1];
      const droga = mediana('droga'), klatki = mediana('klatki');
      const opis = a => a.map(r => `${r.droga}/${r.klatki}/${r.postoj}${r.rozpedzony ? etykieta(' (rozpędzony)', ' (boosted)') : ''}`).join(', ');
      krok.widok = `↑ ${opis(seria)} ↓ ${opis(dol)}`;
      const pelne = seria.filter(r => !r.poczatek);
      if (pelne.length < 3) krok.blad = etykieta('Za krótka historia', 'History too short');
      // Urwany rozpęd widać w drodze (324: 555 do 1387 px wobec 2510). Klatki liczymy ze zdarzeń scroll głównego
      // wątku, który w tym kroku jest 4× wolniejszy i montuje historię, więc ich liczba waha się bez winy obrazu
      // (28.12: pełne 2510 px przy 53 klatkach wobec progu 54,4). Próg klatek łapie już tylko postój (324: 6 do 17).
      else if (!droga || !klatki || pelne.some(r => r.droga < .8 * droga || (!r.rozpedzony && r.klatki < .6 * klatki))) {
        krok.blad = etykieta('Przerwany ruch do starszych wiadomości', 'Interrupted scroll towards older messages');
      }
    });
  }
  async function ekran(nazwa, trasa, selektor, lista) {
    await mierz(nazwa, null, async () => {
      await menu();
      await klik(`.j-nawig a[href="#/${trasa}"]:visible`);
      await widac(selektor);
      krok.widok = await page.evaluate(s => {
        const naglowek = probaDnia.widoczny('.j-glowna h1');
        const tresc = probaDnia.widoczny(s);
        return (naglowek?.innerText || tresc?.closest('[aria-label]')?.getAttribute('aria-label') || tresc?.classList[0]) + ` (${document.querySelectorAll(s).length})`;
      }, selektor);
    });
    await przewin(nazwa, lista);
  }
  try {
    await wejdz(false);
    await wejdz(true);
    await rozmowca('f:jarvo', 'Jarvo');
    await oknaRozmowy();
    if (telefon) await historia();
    await rozmowca(null, 'Inny agent');
    await rozmowca('f:jarvo', 'Powrót do Jarva');
    await mierz('Starsze wiadomości', null, async () => {
      const os = el('.j-watek-s:visible');
      const n = await os.locator('.j-os > *').count();
      await os.locator('.j-wczesniej').waitFor({ state: 'attached' });
      await start();
      await os.locator('.j-wczesniej').scrollIntoViewIfNeeded();
      const po = await czekaj(n => {
        const ile = probaDnia.os()?.querySelectorAll('.j-os > *').length;
        return ile > n && ile;
      }, n);
      krok.widok = `${etykieta('Elementy osi', 'Timeline items')}: ${n} → ${po}`;
    });
    await mierz('Rozmowa próbna', 500, async () => {
      await menu();
      if (await el('.j-inne[aria-expanded="false"]').count()) await klik('.j-inne');
      await klik('.j-szukaj-m');
      await klik(page.getByRole('menuitem', { name: etykieta('Rozmowa próbna', 'Trial conversation') }));
      await widac('.j-start .j-komp-pole');
      const proba = etykieta('Rozmowa próbna', 'Trial conversation');
      await czekaj(etykieta => location.hash === '#/nowa?proba=1'
        && probaDnia.widoczny('.j-start .j-komp-pod')?.textContent.includes(etykieta)
        && probaDnia.widoczny('.j-gora .j-tag'), proba);
      if (await el('.j-start [data-gotowosc="pierwsza"], .j-start [data-gotowosc="poznajmy"], .j-start-pod').count())
        throw new Error('Z rozmowy próbnej można rozpocząć pracę poza próbą');
      krok.widok = proba;
    });
    const pole = el('.j-start .j-komp-pole');
    await mierz('Pisanie', null, async () => {
      await klik(pole);
      await page.keyboard.press('J');
      await czekaj(() => document.activeElement?.value === 'J');
      krok.widok = 'J';
    });
    await mierz('Załącznik', null, async () => {
      await el('.j-start input[type=file]').setInputFiles({ name: 'proba.png', mimeType: 'image/png',
        buffer: Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=', 'base64') });
      await widac('.j-start .j-zal-x');
      krok.widok = await el('.j-start .j-zal-n').innerText();
    });
    await mierz('Zdjęcie załącznika', null, async () => {
      await klik('.j-start .j-zal-x');
      await el('.j-start .j-zal-p').waitFor({ state: 'detached' });
      krok.widok = etykieta('Bez załącznika', 'No attachment');
    });
    await wybierak('Wybór modelu', '.j-start .j-pig', '.j-wm .j-wm-g');
    if (lokalna) {
      await page.screenshot({ path: join(katalog, `${szerokosc}-${jezyk}-model.png`) });
      await page.locator('.j-wm .j-wm-rodzaj').filter({ hasText: etykieta(/^własny serwer$/, /^custom server$/) }).first().waitFor();
    }
    await mierz('Zamknięcie wyboru', 300, async () => {
      await page.keyboard.press('Escape');
      await el('.j-wys.is-model').waitFor({ state: 'detached' });
      krok.widok = await el('.j-start .j-pig').innerText();
    });
    await mierz('Pierwszy znak życia', 1500, async () => {
      const o = await page.evaluate(async sciezka => {
        const r = await fetch(sciezka, { headers: { 'X-Jarvo-Request': '1', 'X-Hermes-Session-Token': window.__HERMES_SESSION_TOKEN__ } });
        const { opcje: o } = await r.json();
        const m = o.modele.find(m => m.biezacy);
        return { model: o.model, wysilek: o.wysilek, grupa: m?.grupa, myslenie: m?.myslenie, rodzaj: o.grupy.find(g => g.slug === m?.grupa)?.rodzaj };
      }, api + '/opcje?agent=jarvo');
      profil.model = o;
      if (lokalna) {
        if (o.model !== 'atrapa' || o.grupa !== 'custom' || o.rodzaj !== 'wlasny') throw Error('Nie potwierdzono lokalnego dostawcy próbnego');
      } else if (!['subskrypcja', 'klucz'].includes(o.rodzaj) || !o.model || o.model === 'atrapa' || /^custom(:|$)/i.test(o.grupa)) {
        throw Error('Nie potwierdzono chmury');
      }
      await pole.fill(pytania[jezyk]);
      await pauza(550);
      await widac('.j-start .j-do-b[data-agent="jarvo"]');
      await page.evaluate(() => probaDnia.sledz());
      brama.uzbroj();
      await klik('.j-start .j-wyslij:enabled');
      await czekaj(() => probaDnia.odp.zycie != null || probaDnia.odp.blad, null, 30000);
      const odp = await page.evaluate(() => probaDnia.odp);
      if (odp.zycie == null) throw Error('Brak sygnału pracy');
      krok.ms = odp.zycie;
      krok.widok = odp.sygnal === 'j-msg-stan' ? etykieta('Stan kolejki', 'Queue status') : odp.sygnal;
    });
    if (profil.rozmowa.id) {
      await mierz('Odpowiedź', null, async () => {
        await czekaj(() => probaDnia.odp.koniec != null || probaDnia.odp.blad, null, 120000);
        const odp = profil.odp = await page.evaluate(() => probaDnia.odp);
        const o = profil.model;
        odp.narasta = odp.rozmiary.length > 1 && odp.rozmiary[0][0] < odp.koniec;
        // Hermes nie wypełnia flagi myslenie w katalogu. Nie zastępujemy myśli napisem „pracuje”.
        odp.wymagana = lokalna || !['off', 'none'].includes(o.wysilek) && (o.myslenie || !!o.wysilek || /deepseek[/-](r1|v4)|gpt-[56]|^o[134]/i.test(o.model));
        krok.ms = odp.koniec;
        krok.widok = `391: ${!!odp.poprawna}, ${etykieta('myśl', 'thought')}: ${odp.mysl ?? '∅'}, ${etykieta('krok', 'step')}: ${odp.krok ?? '∅'}, ${etykieta('narasta', 'streaming')}: ${odp.narasta} (${odp.rozmiary.length})`;
        if (!odp.poprawna) krok.blad = etykieta('Brak wyniku 391', 'Missing result 391');
        else if (odp.wymagana && odp.mysl == null) krok.blad = etykieta('Brak myślenia', 'No thinking visible');
      });
      await mierz('Stan po odpowiedzi', null, async () => {
        await menu();
        const jarvo = el('.j-rozm[data-rozmowca="f:jarvo"]');
        await jarvo.scrollIntoViewIfNeeded();
        const stan = jarvo.locator('.j-st');
        await widac('.j-rozm[data-rozmowca="f:jarvo"] .j-st');
        krok.widok = (await stan.textContent()).trim();
        krok.watekPracuje = !!(await page.locator('.j-glowna .j-zywo:visible, .j-glowna .j-msg-ag.is-zywy:visible').count());
        krok.serwer = await brama.stan();
        if (krok.widok !== etykieta('wolny', 'idle') || krok.watekPracuje || krok.serwer.aktywne !== 0) {
          krok.blad = etykieta('Jarvo nie jest wolny', 'Jarvo is not idle');
        }
      });
    }
    await ekran('Oś floty', 'os', '.j-ost-serwer, .j-ost-zdanie, .j-osf-l', '.j-osf .j-rap-tresc');
    await mierz('Zadania dnia', null, async () => {
      const [odp] = await Promise.all([
        page.waitForResponse(r => r.url().includes('/flota/os?dzien=') && r.ok()),
        klik('.j-osf .j-rap-nawig > button:first-child:enabled'),
      ]);
      const { dzien, zadania } = await odp.json();
      await czekaj(({ dzien, ids }) => location.hash === `#/os/${dzien}`
        && ids.includes(probaDnia.widoczny('.j-osf-l')?.closest('[data-zadanie]')?.dataset.zadanie),
      { dzien, ids: zadania.map(z => z.id) });
      krok.widok = `${await el('.j-osf-sekcja').innerText()}, ${await page.locator('.j-osf-l').count()}`;
    });
    await przewin('Zadania dnia', '.j-osf .j-rap-tresc');
    await mierz('Treść zadania', null, async () => {
      await klik('.j-osf-w .j-osf-l');
      await el('.j-osf-prompt').waitFor();
      await el('.j-osf-prompt').scrollIntoViewIfNeeded();
      await widac('.j-osf-prompt');
      krok.widok = await el('.j-osf-h').innerText();
    });
    await ekran('Aktualizacje', 'aktualizacje', '.j-akt-lista, .j-brief-tresc', '.j-rap-tresc:visible, .j-brief-tresc:visible');
    await ekran('Mózg', 'mozg', '.j-mozg-wiersz', '.j-mozg-wejscie:visible');
    await ekran('Ustawienia', 'ustawienia', '.j-sz-p', telefon ? '.j-sz-nav' : '.j-sz-tresc');
    for (const nazwa of ['Użycie', 'Powrót do Użycia']) {
      await mierz(nazwa, 300, async () => {
        await klik('[data-sekcja="uzycie"]');
        await widac('.j-uz-k');
        krok.widok = `${etykieta('Konta', 'Accounts')}: ${await page.locator('.j-uz-k').count()}, ${etykieta('limity', 'meters')}: ${await page.locator('.j-uz [role=meter]').count()}`;
      });
      if (nazwa === 'Użycie') {
        await klik(telefon ? '.j-sz-wroc' : '[data-sekcja="rozmowcy"]');
        await el('.j-uz-k:visible').waitFor({ state: 'hidden' });
        await pauza(600);
      }
    }
  } catch (e) {
    profil.blad = e.message.split('\n')[0];
  } finally {
    try { await brama.sprzataj(); } catch (e) { profil.bladSprzatania = e.message; }
    await page.close();
    if (!android) await kontekst.close();
    brama.zamknij();
    profil.ok = !profil.blad && !profil.bladBramki && !profil.bladSprzatania
      && profil.rozmowa.usunieta === true && profil.odp?.poprawna === true && profil.kroki.every(k => k.ok);
    zapisz();
  }
}

console.log(plik);
const browser = android ? await chromium.connectOverCDP(android) : await chromium.launch({ executablePath: env.CHROME_PATH || undefined, args: ['--disable-gpu', '--renderer-process-limit=2'] });
try {
  for (const szerokosc of android ? [390] : [390, 1366]) {
    for (const jezyk of ['pl', 'en']) await przebieg(browser, szerokosc, jezyk);
  }
} finally {
  await browser.close();
  wynik.sekundy = ms((Date.now() - wynik.od) / 1000);
  if (!android) wynik.bledy = sprawdz(wynik);
  if (wersjaInstalacji() !== wynik.sha) throw Error('Zmiana instalacji w trakcie próby. Installation changed during the run.');
  wynik.zakonczono = true;
  zapisz();
}
console.table(wynik.profile.flatMap(p => p.kroki.map(k => ({ px: k.px || p.szerokosc, lang: p.jezyk, krok: k.nazwa,
  ms: k.ms, limit: k.prog, wynik: k.ok ? 'OK' : 'FAIL', konsola: k.konsola.length, siec: k.siec.length, CLS: k.cls,
  '>50': k.dlugie.length, widok: k.widok }))));
console.table(wynik.profile.map(p => ({ px: p.szerokosc, lang: p.jezyk, wynik: p.ok ? 'OK' : 'FAIL',
  model: p.model?.model, id: p.rozmowa.id, POST: p.rozmowa.post, DELETE: p.rozmowa.delete, GET: p.rozmowa.po,
  blad: p.bladSprzatania || p.bladBramki || p.blad || '' })));
console.log(plik, `${wynik.sekundy} s`);
if (wynik.bledy?.length) console.error(wynik.bledy.join('\n'));
if (wynik.bledy?.length || !wynik.profile.every(p => p.ok)) process.exitCode = 1;
