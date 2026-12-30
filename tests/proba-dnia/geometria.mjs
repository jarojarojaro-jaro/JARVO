// node tests/proba-dnia/geometria.mjs http://127.0.0.1:9119/jarvo
// Sprawdzamy rzeczywiste prostokąty po ułożeniu przez przeglądarkę, bez wykonywania akcji zapisu.
import { createRequire } from 'node:module';
import { pathToFileURL } from 'node:url';

// Współrzędne w CSS px. Zawartość list może wyjść za krawędź przewijanego obszaru, ale nie poza jego szerokość.
export function pomiar(korzen, dotyk) {
  const dokument = korzen.ownerDocument, okno = dokument.defaultView;
  const { innerWidth, innerHeight } = okno;
  const bledy = new Set(), pola = [];
  const nazwa = e => [e.localName, ...e.classList].join('.');
  const widac = e => e.checkVisibility({ opacityProperty: true, visibilityProperty: true }) && !e.closest('[inert],.j-sr');
  const kontrolki = 'button,summary,select,textarea,input:not([type=hidden]),a.j-btn,.j-gora-apl,.j-dok-rozm a,.j-nawig a,.j-mozg-wiersz,.j-mozg-zewn,[role=option],[role=tab],[role=button]';
  const r = korzen.getBoundingClientRect();
  if (r.left < -1 || r.right > innerWidth + 1 || r.top < -1 || r.bottom > innerHeight + 1) bledy.add(`${nazwa(korzen)} poza ekranem`);
  for (const pole of korzen.querySelectorAll(kontrolki)) {
    if (!widac(pole)) continue;
    const e = pole.closest('label') || pole, b = e.getBoundingClientRect();
    if (!b.width || !b.height) continue;
    const x = b.left + b.width / 2, y = b.top + b.height / 2;
    let przewijane = false, ukryte = false;
    for (let rodzic = e.parentElement; rodzic && rodzic !== korzen.parentElement; rodzic = rodzic.parentElement) {
      const s = okno.getComputedStyle(rodzic);
      if (s.overflowX === 'visible' && s.overflowY === 'visible') continue;
      const p = rodzic.getBoundingClientRect();
      if (/auto|scroll/.test(s.overflowY) && rodzic.scrollHeight > rodzic.clientHeight + 1 && (y < p.top || y > p.bottom)) {
        ukryte = true;
        break;
      }
      if (/auto|scroll/.test(s.overflowX) && rodzic.scrollWidth > rodzic.clientWidth + 1 && (x < p.left || x > p.right)) przewijane = true;
    }
    if (ukryte || przewijane) continue;
    const n = nazwa(pole);
    if (dotyk && Math.min(b.width, b.height) < 39.99) bledy.add(`${n} ma ${Math.round(b.width)} × ${Math.round(b.height)} px`);
    if (b.left < -1 || b.right > innerWidth + 1 || y < 0 || y > innerHeight) bledy.add(`${n} poza ekranem`);
    const naWierzchu = dokument.elementFromPoint(x, y);
    if (naWierzchu && !e.contains(naWierzchu) && !pole.disabled && okno.getComputedStyle(e).pointerEvents !== 'none') {
      bledy.add(`${n} zasłonięty przez ${nazwa(naWierzchu)}`);
    }
    for (const [inny, a] of pola) {
      if (inny.contains(e) || e.contains(inny)) continue;
      const w = Math.min(b.right, a.right) - Math.max(b.left, a.left);
      const h = Math.min(b.bottom, a.bottom) - Math.max(b.top, a.top);
      // Karta zdjęcia mieści też osobne akcje w stopce. Dla celu w całości wewnątrz
      // drugiego o dostępności obu rozstrzyga trafienie w środek, nie sam obrys karty.
      if (w > 1 && h > 1 && w * h < Math.min(a.width * a.height, b.width * b.height) - 1) {
        bledy.add(`Nachodzą na siebie ${nazwa(inny)} i ${n}`);
      }
    }
    pola.push([e, b]);
  }
  if (!pola.length) bledy.add('Brak widocznych kontrolek');
  return { ile: pola.length, bledy: [...bledy] };
}

// getImageData zwraca RGB bez przemnożenia przez krycie. Dopiero na nieprzezroczystym
// tle dokumentu można przejść z sRGB do liniowej luminancji.
export function kontrastMapy({ tlo, tekst, podklad }) {
  const jasnosc = kolor => {
    const alfa = kolor[3] / 255;
    const kanal = i => {
      const x = (kolor[i] * alfa + podklad[i] * (1 - alfa)) / 255;
      return x <= .04045 ? x / 12.92 : ((x + .055) / 1.055) ** 2.4;
    };
    return .2126 * kanal(0) + .7152 * kanal(1) + .0722 * kanal(2) + .05;
  };
  const a = jasnosc(tlo), b = jasnosc(tekst);
  return Math.max(a, b) / Math.min(a, b);
}

export async function sprawdzPanel(page, adres, szerokosc, jezyk, { mapa = true } = {}) {
  const tel = szerokosc === 390, problemy = [];
  let liczba = 0;
  const sprawdz = async (nazwa, selektor) => {
    const korzen = page.locator(selektor).first();
    await korzen.waitFor({ state: 'visible' });
    await page.evaluate(() => document.fonts.ready);
    // Poczekaj na koniec wejścia paska lub arkusza, nie na nieskończone animacje pracy.
    await korzen.evaluate(async e => {
      const ruch = e.getAnimations({ subtree: true }).filter(a => a.effect.getTiming().iterations !== Infinity);
      await Promise.allSettled(ruch.map(a => a.finished));
    });
    const { ile, bledy } = await korzen.evaluate(pomiar, tel);
    if (process.env.JARVO_ZRZUT && (nazwa === 'Nowa rozmowa' || nazwa === 'Nawigacja')) {
      const ekran = nazwa === 'Nawigacja' ? 'menu' : 'nowa';
      await page.screenshot({ path: `${process.env.JARVO_ZRZUT}/${szerokosc}-${jezyk}-${ekran}.png` });
    }
    liczba += ile;
    for (const opis of bledy) problemy.push(`${nazwa}: ${opis}`);
  };
  const idz = async (trasa, cel) => {
    const url = new URL(page.url() === 'about:blank' ? adres : page.url());
    url.hash = `#/${trasa}`;
    await page.goto(url.href, { waitUntil: 'domcontentloaded' });
    await page.locator(`.jarvo-app[lang=${jezyk}]`).locator(cel).first().waitFor({ state: 'visible' });
  };
  await idz('nowa', '.j-start textarea');
  await sprawdz('Nowa rozmowa', '.j-glowna');
  if (tel) await page.locator('.j-menu-btn:visible').first().tap();
  await sprawdz('Nawigacja', '.j-pasek');
  if (tel) {
    await page.keyboard.press('Escape');
    await page.locator('.j-pasek').waitFor({ state: 'hidden' });
  }
  await idz('o/f:jarvo', '.j-watek-s:visible .j-os > :not(.j-os-gora,.j-pasek-pusto)');
  await sprawdz('Rozmowa', '.j-glowna');
  if (!tel) {
    const menu = page.locator('.j-gora > [aria-haspopup=menu]');
    await menu.hover();
    const dymek = await menu.locator('.j-tip').boundingBox();
    if (!dymek || dymek.x < 0 || dymek.x + dymek.width > szerokosc + 1) problemy.push('Podpowiedź menu rozmowy poza ekranem');
  }
  for (const t of await page.locator('.j-dok > .j-po.is-zadania:visible .j-po-t').all()) {
    if (await t.evaluate(e => {
      const r = e.getBoundingClientRect(), pole = e.closest('.j-dok').querySelector('[data-kompozytor]');
      return e.scrollWidth > e.clientWidth + 1 || r.left < 0 || r.right > innerWidth || r.top < 0
        || r.bottom > (pole ? pole.getBoundingClientRect().top : innerHeight);
    })) problemy.push('Nie widać całego stanu zadań nad polem wiadomości');
  }
  const kroki = page.locator('.j-watek-s:visible .j-kroki-b[aria-expanded=false]').last();
  if (await kroki.isVisible()) {
    await kroki.click();
    await sprawdz('Kroki', '.j-watek-s:visible');
    await sprawdz('Powrót do odpowiedzi', '.j-dok:visible');
  }
  const aplikacja = page.locator('.j-dok-rozm a[href^="#/app/"]').first();
  if (tel && await aplikacja.isVisible()) {
    const agent = (await aplikacja.getAttribute('href')).split('/')[2];
    await idz(`o/f:${agent}`, '.j-gora-apl');
    await sprawdz('Powrót do aplikacji', '.j-gora');
  }
  await idz('ustawienia', '.j-sz-nav');
  await sprawdz('Ustawienia', '.j-ust');
  await page.locator('.j-sz-p[data-sekcja=zespol]').click();
  await page.locator('.j-zespol-l').waitFor();
  await page.locator('.j-sz-tresc').evaluate(e => e.scrollTo({ top: e.scrollHeight, behavior: 'instant' }));
  if (tel) await page.locator('.j-sz-wroc').click();
  await page.locator('.j-sz-p[data-sekcja=eksport]').click();
  await page.locator('.j-eks').waitFor();
  const przewiniecie = await page.locator('.j-sz-tresc').evaluate(e => e.scrollTop);
  if (przewiniecie > 1) problemy.push(`Eksport otwarty ${przewiniecie} px poniżej początku po przejściu z Zespołu`);
  await sprawdz('Eksport', '.j-ust');
  await idz('aktualizacje', '.j-akt-lista,.j-brief,.j-rap.is-brief');
  await sprawdz('Aktualizacje', '.j-rap');
  await idz('os', '.j-osf-szukaj');
  await page.locator('.j-osf-szukaj').evaluate(e => e.scrollIntoView({ block: 'center', behavior: 'instant' }));
  await sprawdz('Oś floty', '.j-osf');
  if (mapa) {
    await idz('mozg', '.j-mozg-wejscie');
    await sprawdz('Mózg', '.j-mozg');
    const piksele = await page.locator('.j-mozg-wejscie').evaluate(lista => {
      // Na mapie czarne tło prześwituje przez półprzezroczyste karty. Mierz dwa
      // kolory po złożeniu warstw, a nie osobno poprawne tokeny jasnego motywu.
      const k = new OffscreenCanvas(1, 1).getContext('2d', { willReadFrequently: true });
      const naglowek = lista.querySelector('h2') || lista;
      const maluj = kolor => {
        k.fillStyle = kolor;
        k.fillRect(0, 0, 1, 1);
      };
      const tla = el => {
        if (el.parentElement) tla(el.parentElement);
        maluj(getComputedStyle(el).backgroundColor);
      };
      tla(naglowek);
      const tlo = Array.from(k.getImageData(0, 0, 1, 1).data);
      maluj(getComputedStyle(naglowek).color);
      const tekst = Array.from(k.getImageData(0, 0, 1, 1).data);
      const schemat = getComputedStyle(document.documentElement).colorScheme;
      const ciemny = schemat.includes('dark') && (!schemat.includes('light') || matchMedia('(prefers-color-scheme: dark)').matches);
      return { tlo, tekst, podklad: ciemny ? [0, 0, 0] : [255, 255, 255] };
    });
    const kontrast = kontrastMapy(piksele);
    if (kontrast < 4.5) problemy.push(`Mózg: kontrast listy ${kontrast.toFixed(2)}:1`);
  }
  console.log(`${jezyk} ${szerokosc} px: ${liczba} kontrolek, ${problemy.length} naruszeń`);
  return problemy;
}

async function uruchom() {
  const adres = new URL(process.argv[2]);
  if (adres.pathname === '/') adres.pathname = '/jarvo';
  const { chromium } = createRequire(import.meta.url)(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser = await chromium.launch({ executablePath: process.env.CHROME_PATH || undefined });
  try {
    for (const width of [390, 1366]) for (const jezyk of ['pl', 'en']) {
      const tel = width === 390;
      const ctx = await browser.newContext({ viewport: { width, height: tel ? 844 : 768 }, isMobile: tel, hasTouch: tel, locale: jezyk });
      try {
        await ctx.route('**/*', route => {
          const req = route.request(), url = new URL(req.url());
          if (url.origin !== adres.origin || req.method() !== 'GET' || /\/(reactor|lokalne|env)(\/|$)/.test(url.pathname)) return route.abort();
          return route.continue();
        });
        await ctx.routeWebSocket('**/*', ws => ws.close());
        await ctx.addInitScript(j => {
          if (window !== top) return;
          localStorage.setItem('hermes-locale', j);
          localStorage.setItem('jarvo.ustawienia.v1', JSON.stringify({ motyw: 'jasny', tars: 1 }));
        }, jezyk);
        const page = await ctx.newPage();
        page.setDefaultTimeout(10000);
        const bledy = await sprawdzPanel(page, adres, width, jezyk);
        if (bledy.length) { console.error(bledy.join('\n')); process.exitCode = 1; }
      } finally { await ctx.close(); }
    }
  } finally { await browser.close(); }
}

if (import.meta.url === pathToFileURL(process.argv[1]).href) await uruchom();
