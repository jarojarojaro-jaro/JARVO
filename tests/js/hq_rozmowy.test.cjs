// Chromium z systemu, NODE_PATH: react@18 react-dom@18 playwright-core.
// Aplikacja 295 i jej HTTP/SSE; tylko serwer rozmów ma kontrolowane opóźnienia.
"use strict";
const fs = require("node:fs"), path = require("node:path"), http = require("node:http");
const assert = require("node:assert/strict");
const { chromium } = require("playwright-core");
const web = path.resolve(__dirname, "../../hq/web");
const czytaj = (f) => fs.readFileSync(path.join(web, f), "utf8");
const kod = fs.readdirSync(path.join(web, "src")).filter((f) => f.endsWith(".js")).sort().map((f) => czytaj(`src/${f}`)).join("\n");
const biblioteka = (n) => fs.readFileSync(path.join(path.dirname(require.resolve(n)), `umd/${n}.production.min.js`), "utf8");
const skrypty = `${biblioteka("react")}\n${biblioteka("react-dom")}\n${czytaj("vendor/htm.umd.js")}
window.__HERMES_PLUGIN_SDK__ = {React, hooks: React, fetchJSON: (url, init) => fetch(url, init).then(r => r.json())};
(function(){${kod}\n})();
ReactDOM.createRoot(document.querySelector('#root')).render(React.createElement(window.__JARVO_APP__.App));`;
const css = czytaj("style.css");
const A = "w_" + "a".repeat(21), B = "w_" + "b".repeat(21);
const modele = ["alpha", "beta"], poziomy = { alpha: ["off", "low", "high"], beta: ["off", "medium"] };
// --wybor: zatrzymujemy komendę PRZED zmianą dostawcy. Wiadomość trafia do skrzynki
// tego dostawcy, który obowiązywał w chwili odebrania POST, nie w chwili odpowiedzi.
async function zmianaModelu(page, lang, zapisy, skrzynki) {
  const pole = page.locator(".j-komp-pole:visible"), przycisk = page.locator(".j-wyslij:visible");
  const wybierz = async (model) => {
    await page.locator(".j-pig-w button:visible").first().click();
    await page.locator(`.j-wm-m[title="${model}"]`).click();
  };
  const komenda = () => {
    const blokada = new Promise((ok) => zapisy.push(ok));
    return Promise.all([blokada, page.waitForRequest((r) => r.method() === "POST" && r.url().endsWith("/komendy"))]).then(([zwolnij]) => zwolnij);
  };
  const wiadomosc = () => page.waitForResponse((r) => r.url().endsWith("/wiadomosci"));
  const zatrzymaj = async (akcja) => {
    const otrzymano = komenda();
    await akcja();
    return otrzymano;
  };
  const wybierzBeta = () => wybierz("beta");
  const wyslij = () => lang === "pl" ? pole.press("Enter") : przycisk.click();
  const plik = { name: "test.txt", mimeType: "text/plain", buffer: Buffer.from("abc") };
  const obraz = { name: "test.png", mimeType: "image/png", buffer: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=", "base64") };
  await pole.fill("marker-1");
  const odblokuj = await zatrzymaj(wybierzBeta);
  await wyslij();
  // Stary kod czyścił pole i uruchamiał POST w tym samym zdarzeniu.
  if (!await pole.inputValue()) await page.waitForFunction(() => performance.getEntriesByType("resource").some((x) => x.name.endsWith("/wiadomosci")));
  console.log(JSON.stringify({ lang, etap: "przed zapisem", skrzynki, pole: await pole.inputValue() }));
  assert.deepEqual(skrzynki, { test: [], drugi: [] });
  assert.equal(await pole.inputValue(), "marker-1");
  await wyslij();
  const przyjeto = wiadomosc();
  odblokuj(200);
  await przyjeto;
  assert.equal(await pole.inputValue(), "");
  assert.deepEqual(skrzynki.drugi.map((x) => x.tekst), ["marker-1"]);

  await pole.fill("marker-2");
  await page.locator(".j-komp input[type=file]").setInputFiles([plik, obraz]);
  await page.locator(".j-zal-n").nth(1).waitFor();
  const pierwszy = await zatrzymaj(() => wybierz("alpha"));
  await wyslij();
  await wybierzBeta();
  const drugi = komenda();
  pierwszy(200);
  const odmowa = await drugi;
  // Odpowiedź na plan omija kompozytor i trafia wprost do akcji wysłania.
  await page.locator('[data-tak="tak"]').click();
  assert.deepEqual(skrzynki.test, []);
  odmowa(lang === "pl" ? "odmowa" : 422);
  const blad = page.getByText(lang === "pl" ? /Nie wysłano wiadomości/ : /Message not sent/).first();
  await blad.waitFor();
  assert.equal(await pole.inputValue(), "marker-2");
  assert.deepEqual((await page.locator(".j-zal-n").allTextContents()).sort(), ["test.png", "test.txt"]);
  console.log(JSON.stringify({ lang, etap: "odmowa", komunikat: await blad.innerText(), pole: await pole.inputValue(), pliki: await page.locator(".j-zal-n").allTextContents() }));
  await wyslij();
  assert.equal(await pole.inputValue(), "marker-2");
  await page.locator('.j-pig-w button[title^="alpha:"]').waitFor();
  const ponow = await zatrzymaj(wybierzBeta);
  await wyslij();
  const wynik = wiadomosc();
  ponow(200);
  await wynik;
  assert.deepEqual(skrzynki.test, []);
  assert.deepEqual(skrzynki.drugi.map((x) => x.tekst), ["marker-1", "marker-2"]);
  assert.deepEqual(skrzynki.drugi[1].zalaczniki, ["/test.txt"]);
  assert.equal(skrzynki.drugi[1].obrazy[0].nazwa, "test.png");

  // Komenda spoza stopki też chroni wątek A, ale nie blokuje B.
  await pole.fill("/model alpha --provider test");
  const czeka = await zatrzymaj(() => pole.press("Enter"));
  await pole.fill("marker-3");
  await wyslij();
  assert.equal(await pole.inputValue(), "marker-3");
  await page.locator(`a[href="#/r/${B}"]`).first().click();
  await page.locator('.j-pig-w button[title^="alpha:"]').waitFor();
  await pole.fill("marker-B");
  await Promise.all([wiadomosc(), wyslij()]);
  assert.deepEqual(skrzynki.test.map((x) => x.tekst), ["marker-B"]);
  const koniec = page.waitForResponse((r) => r.request().method() === "POST" && r.url().endsWith("/komendy"));
  czeka(200);
  await koniec;
  assert.deepEqual(skrzynki.drugi.map((x) => x.tekst), ["marker-1", "marker-2"]);
  console.log(JSON.stringify({ lang, etap: "koniec", test: skrzynki.test.map((x) => x.tekst), drugi: skrzynki.drugi.map((x) => x.tekst) }));
}
async function proba(browser, lang, pierwsza, telefon) {
  const pl = lang === "pl", wynik = pl ? "Raport jest gotowy" : "The report is ready";
  const wpis = (i, tekst) => ({ id: `m${i}`, tekst, ts: i, rodzaj: "agent", agent: "jarvo", kroki: [], pliki: [], przebieg_id: `p${i}` });
  const osie = { [A]: Array.from({ length: 1020 }, (_, i) => wpis(i, `${pl ? "Historia" : "History"} ${i}`)), [B]: [wpis(0, "B")] };
  const watki = [A, B].map((id, i) => ({ id, tytul: i ? "B" : "A", koordynator: "jarvo", aktywnosc_at: i ? 1 : 1020 }));
  const wybor = { [A]: "alpha", [B]: "alpha" }, pobrania = [], bledy = [];
  const wyscig = pierwsza === "wybor", skrzynki = { test: [], drugi: [] };
  const dostawca = (m) => wyscig && m === "beta" ? "drugi" : "test";
  const zapisy = [];
  if (wyscig) osie[A].at(-1).czeka_na_tak = true;
  let sse, oddajHistorie;
  const server = http.createServer(async (req, res) => {
    const { pathname, searchParams } = new URL(req.url, "http://localhost");
    const wyslij = (typ, tekst) => { res.setHeader("Content-Type", `${typ}; charset=utf-8`); res.end(tekst); };
    const json = (x, ms = 0) => setTimeout(() => wyslij("application/json", JSON.stringify(x)), ms);
    if (pathname === "/") return wyslij("text/html", `<meta name="viewport" content="width=device-width, initial-scale=1"><link rel="stylesheet" href="/styl"><div id="root"></div><script>localStorage.setItem('hermes-locale','${lang}')</script><script src="/js"></script>`);
    if (pathname === "/js") return wyslij("application/javascript", skrypty);
    if (pathname === "/styl") return wyslij("text/css", css);
    const co = pathname.split("/").at(-1);
    if (co === "strumien") {
      sse = res;
      res.writeHead(200, { "Content-Type": "text/event-stream" });
      return res.write('event: hello\ndata: {"epoka":"e","kursor":"e.1"}\n\n');
    }
    if (co === "app") return json({ gotowosc: { brama: "ok", model: { polaczony: true },
      profil_wlasciciela: pl, pierwsza_sesja: "" }, agenci: [{ name: "jarvo", nazwa: "Jarvo" }],
      rozmowcy: telefon ? [{ klucz: "f:jarvo", watek_id: A, nazwa: "Jarvo", zaplecze: "hermes", cel: "jarvo" }] : [] });
    if (co === "rozmowy") return json({ watki });
    if (co === "upload") return json({ path: "/test.txt", name: "test.txt", size: 3, kind: "text" });
    if (co === "komendy" && req.method === "POST") {
      let body = "";
      for await (const chunk of req) body += chunk;
      const { tekst, watek } = JSON.parse(body);
      if (wyscig) {
        const status = await new Promise((ok) => zapisy.shift()(ok));
        if (status === "odmowa") return json({ wynik: { ok: false, wynik: "Odmowa", wynik_en: "Denied" } });
        if (status !== 200) { res.statusCode = status; return json({ blad: { komunikat: "Odmowa", komunikat_en: "Denied" } }); }
      }
      wybor[watek] = tekst.split(" ")[1];
      return json({ wynik: { ok: true } }, 60);
    }
    const w = watki.find((x) => pathname.includes(x.id));
    if (!w) return json({});
    const id = w.id, model = wybor[id];
    if (co === "wiadomosci" && req.method === "POST") {
      let body = "";
      for await (const chunk of req) body += chunk;
      skrzynki[dostawca(model)].push(JSON.parse(body));
      return json({ przebiegi: [] });
    }
    const licznik = { model, dostawca: dostawca(model), wysilek: poziomy[model][1], poziomy: poziomy[model], zaplecze: "hermes" };
    if (co === id) return json({ watek: w }, id === A && osie[A].length > 1020 ? 650 : 0);
    if (co === "licznik") return json({ licznik }, 100);
    if (co === "opcje") return json({ opcje: { ...licznik, grupy: wyscig ? ["test", "drugi"].map((slug) => ({ slug, nazwa: slug, rodzaj: "lokalny" })) : [{ slug: "test", nazwa: "Test" }],
      modele: modele.map((m) => ({ model: m, provider: dostawca(m), grupa: dostawca(m), nazwa: m.toUpperCase(), biezacy: m === model })) } }, 340);
    if (co === "os") {
      const o = osie[id], od = Number(searchParams.get("po")), doIdx = Number(searchParams.get("przed")) || o.length;
      const a = od || Math.max(0, doIdx - 80), b = Math.min(doIdx, a + 80);
      if (id === A) pobrania.push([a, b]);
      if (searchParams.has("przed")) await new Promise((ok) => { oddajHistorie = ok; });
      return json({ pozycje: o.slice(a, b), po: String(b), przed: a ? String(a) : null }, 40);
    }
    return json({});
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const page = await browser.newPage({ viewport: { width: telefon ? 390 : 1280, height: 800 }, hasTouch: true, isMobile: telefon });
  page.on("pageerror", (e) => bledy.push(e.message));
  page.setDefaultTimeout(3500);
  if (wyscig && process.env.SLAD) await page.context().tracing.start({ screenshots: true, snapshots: true });
  try {
    await page.goto(`http://127.0.0.1:${server.address().port}/#/${telefon ? "o/f:jarvo" : `r/${A}`}`);
    if (wyscig) {
      await zmianaModelu(page, lang, zapisy, skrzynki);
      assert.deepEqual(bledy, []);
      return;
    }
    const teraz = () => page.evaluate(() => performance.now());
    const otworz = async (co) => {
      const m = co === "model";
      // Obie szerokości: pierwsza dostępna klatka, bez czekania na koniec animacji.
      const punkt = await page.waitForFunction(([sel, wynik]) => {
        const el = document.querySelector(sel);
        if (!el?.checkVisibility({ opacityProperty: true, visibilityProperty: true })) return false;
        const r = el.getBoundingClientRect(), x = r.left + r.width / 2, y = r.top + r.height / 2;
        if (!el.contains(document.elementFromPoint(x, y))) return false;
        // Pomiar w tej samej przeglądarce od wejścia zdarzenia. Nie doliczamy czasu
        // powrotu do procesu testowego i nie czekamy na zakończenie obsługi tap().
        window.czasWyboru = new Promise((ok) => el.addEventListener("pointerdown", (e) => {
          const klatka = () => {
            const cel = document.querySelector(wynik);
            if (cel?.checkVisibility({ opacityProperty: true, visibilityProperty: true })) {
              const b = cel.getBoundingClientRect();
              if (b.height && cel.contains(document.elementFromPoint(b.left + b.width / 2, b.top + b.height / 2))) {
                ok(Math.round(performance.now() - e.timeStamp));
                return;
              }
            }
            requestAnimationFrame(klatka);
          };
          requestAnimationFrame(klatka);
        }, { once: true }));
        return { x, y };
      }, [m ? ".j-pig-w button" : ".j-pig-w .is-zb", m ? '.j-wm-m[aria-current="true"]' : '.j-ww-suwak']);
      const { x, y } = await punkt.jsonValue();
      await page.touchscreen.tap(x, y);
      const okno = page.getByRole("dialog", { name: m ? (pl ? "Wybór modelu" : "Model picker") : (pl ? "Wysiłek myślenia" : "Thinking effort") });
      const cel = okno.locator(m ? '.j-wm-m[aria-current="true"]' : '.j-ww-suwak');
      const ms = await (await page.waitForFunction(() => window.czasWyboru)).jsonValue();
      if (telefon) assert.ok(await page.evaluate(() => document.elementFromPoint(8, 8)?.classList.contains("j-wys-tlo")),
        "zasłona okna ma od razu blokować dotyk nagłówka rozmowy");
      const stan = await cel.evaluate((el) => el.title || el.getAttribute("aria-valuetext"));
      if (stan !== (m ? wybor[A] : poziomy[wybor[A]][1])) bledy.push(`${co}: ${stan}`);
      return ms;
    };
    const czas = await otworz(pierwsza);
    if (telefon) {
      console.log(JSON.stringify({ lang, telefon, pierwsza, czas, bledy }));
      assert.deepEqual(bledy, []);
      assert.ok(czas <= 300);
      return;
    }
    if (pierwsza === "wysilek") { await page.keyboard.press("Escape"); await otworz("model"); }
    await page.locator('.j-wm-m[title="beta"]').tap();
    await page.locator('.j-pig-w button[title^="beta:"]').waitFor();
    await otworz("wysilek");
    if (await page.locator(".j-ww-suwak").getAttribute("max") !== "1") bledy.push("beta: max");
    await page.keyboard.press("Escape");
    const link = (id) => page.locator(`a[href="#/r/${id}"]`).first();
    await link(B).click();
    await page.locator('.j-pig-w button[title^="alpha:"]').waitFor();
    osie[A].push(wpis(1020, wynik));
    Object.assign(watki[0], { aktywnosc_at: 1021, podglad: wynik });
    sse.write(`id: e.2\nevent: watek.zmiana\ndata: ${JSON.stringify({ watek: watki[0] })}\n\n`);
    const t = await teraz();
    await link(A).click();
    const log = page.getByRole("log");
    await log.getByText(wynik, { exact: true }).waitFor();
    await page.waitForFunction((tekst) => {
      const log = document.querySelector(".j-os"), r = log.parentElement.getBoundingClientRect();
      return [...log.querySelectorAll("p")].some((p) => p.textContent === tekst &&
        p.getBoundingClientRect().top >= r.top && p.getBoundingClientRect().bottom <= r.bottom);
    }, wynik);
    const powrot = Math.round(await teraz() - t);
    await page.locator('.j-pig-w button[title^="beta:"]').waitFor();
    const przewijanie = page.locator(".j-watek-s");
    await przewijanie.evaluate((el) => { el.scrollTop = 500; });
    const dol = page.locator(".j-dodolu:visible");
    await dol.waitFor();
    const [skokNaDol, obszar, wpisywanie] = await Promise.all([dol, przewijanie, page.locator(".j-komp-pole:visible")].map((e) => e.boundingBox()));
    assert.ok(skokNaDol.y >= obszar.y + obszar.height - 1, "Przewiń na dół nie zasłania czytanych wiadomości");
    assert.ok(skokNaDol.x >= wpisywanie.x + wpisywanie.width - 1 && skokNaDol.width >= 44 && skokNaDol.height >= 44,
      "Przycisk ma własne miejsce na dotyk poza polem wiadomości");
    await page.waitForTimeout(600);       // okno osi rośnie w górę, więc liczy się miejsce dymka na ekranie, nie scrollTop
    const widoczny = async () => {
      const id = await przewijanie.evaluate((el) => [...el.querySelectorAll("[data-pozycja]")]
        .find((x) => x.getBoundingClientRect().top >= el.getBoundingClientRect().top).dataset.pozycja);
      const gora = () => page.locator(`[data-pozycja="${id}"]`).evaluate((el) => el.getBoundingClientRect().top), y = await gora();
      return async () => await gora() - y;
    };
    const odCzytanego = await widoczny();
    osie[A].push(wpis(1021, "FIN"));
    const zmianaOsi = (n) => sse.write(`id: e.${n}\nevent: watek.os\ndata: ${JSON.stringify({ watek_id: A })}\n\n`);
    zmianaOsi(3);
    await log.getByText("FIN", { exact: true }).waitFor();
    const skok = await odCzytanego();
    // Rozmowa składa tylko okno osi: ruch w górę odsłania najpierw to, co już pobrane, a blisko góry prosi o starszą
    // stronę. Przed nią dociera nowa wiadomość.
    const wGore = async (koniec) => {
      for (let i = 0; i < 40 && !(await koniec()); i++) {
        await przewijanie.evaluate((el) => { el.scrollTop = Math.max(90, el.scrollTop - el.clientHeight); });
        await page.waitForTimeout(60);
      }
    };
    await wGore(() => !!oddajHistorie);
    assert.ok(oddajHistorie, "przewijanie prosi o starszą stronę");
    await page.waitForTimeout(300);
    const odStarszych = await widoczny();
    osie[A].push(wpis(1022, "FIN 2"));
    zmianaOsi(4);
    await log.getByText("FIN 2", { exact: true }).waitFor();
    oddajHistorie();
    await page.waitForTimeout(900);
    const skokHistorii = await odStarszych();
    const starsza = page.locator('[data-pozycja="m939"]');
    await wGore(() => starsza.count());
    await starsza.waitFor();
    await dol.tap();
    await page.waitForFunction(() => {
      const log = document.querySelector(".j-os"), pole = log.parentElement.getBoundingClientRect();
      const ostatni = [...log.querySelectorAll("p")].find((p) => p.textContent === "FIN 2")?.getBoundingClientRect();
      return ostatni && ostatni.top >= pole.top && ostatni.bottom <= pole.bottom;
    });
    await dol.waitFor({ state: "hidden" });
    console.log(JSON.stringify({ lang, pierwsza, czas, powrot, skok, skokHistorii, pobrania, bledy }));
    assert.ok(Math.abs(skok) <= 1);
    assert.ok(Math.abs(skokHistorii) <= 1);
    assert.ok(czas <= 300 && powrot <= 500);
    if (pierwsza === "model") {
      const wyslane = [];
      page.on("request", (r) => { if (r.url().endsWith("/szkic")) wyslane.push(r.postDataJSON().tekst); });
      const pole = page.locator(".j-komp-pole:visible").first();
      const zwykly = pl ? "Czerwony tramwaj w centrum" : "A red tram near the station";
      const poufny = pl ? "Hasło do serwera to TylkoPrzyklad" : "Password for the server is JustAnExample";
      const probny = pl ? "To jest tylko próba" : "This is only a trial";
      const ime = await page.context().newCDPSession(page);
      await pole.focus();
      const fragment = zwykly.slice(0, -2);
      await ime.send("Input.imeSetComposition", { text: fragment, selectionStart: fragment.length, selectionEnd: fragment.length });
      await page.waitForTimeout(1100);
      assert.equal(await pole.inputValue(), fragment);
      assert.deepEqual(wyslane, []);
      assert.ok(!await page.evaluate((s) => JSON.stringify(localStorage).includes(s), fragment));
      await ime.send("Input.insertText", { text: zwykly });
      await ime.detach();
      await page.waitForFunction(([k, t]) => JSON.parse(localStorage.getItem("jarvo.szkice.v1"))?.[k]?.tekst === t, [A, zwykly]);
      await pole.fill(zwykly + " ");
      await page.waitForFunction(([k, t]) => JSON.parse(localStorage.getItem("jarvo.szkice.v1"))?.[k]?.tekst === t, [A, zwykly + " "]);
      assert.deepEqual(wyslane, [zwykly]);
      await pole.fill(poufny);
      await page.waitForFunction((k) => !JSON.parse(localStorage.getItem("jarvo.szkice.v1"))?.[k], A);
      assert.deepEqual(wyslane, [zwykly, ""]);
      await pole.fill(pl ? "Mój klucz do API: TestOnly937" : "My API  key: TestOnly937");
      await page.waitForTimeout(1100);
      assert.deepEqual(wyslane, [zwykly, ""]);
      assert.ok(!await page.evaluate(() => JSON.stringify(localStorage).includes("TestOnly937")));
      await page.goto(`http://127.0.0.1:${server.address().port}/#/nowa?proba=1`);
      await page.locator(".j-start .j-komp-pole:visible").waitFor();
      await page.locator(".j-gora .j-tag:visible").waitFor();
      const start = page.locator('.j-start [data-gotowosc="pierwsza"], .j-start [data-gotowosc="poznajmy"]');
      assert.equal(await start.count(), 0);
      assert.equal(await pole.inputValue(), "");
      await pole.fill(probny);
      await page.waitForTimeout(1150);
      assert.equal(await pole.inputValue(), probny);
      assert.ok(!wyslane.includes(probny));
      assert.ok(!await page.evaluate((s) => JSON.stringify(localStorage).includes(s), probny));
      await page.goto(`http://127.0.0.1:${server.address().port}/#/nowa`);
      await page.locator(".j-gora .j-tag").waitFor({ state: "detached" });
      await start.locator(".j-got-b:visible").waitFor();
      assert.equal(await start.getAttribute("data-gotowosc"), pl ? "pierwsza" : "poznajmy");
      await page.waitForFunction(() => [...document.querySelectorAll(".j-start .j-komp-pole")].some(e => e.offsetWidth && !e.value));
      const testId = "wp_" + "c".repeat(21);
      watki.push({ id: testId, tytul: "Test", koordynator: "jarvo", aktywnosc_at: 12 });
      osie[testId] = [wpis(0, "Test 1812")];
      wybor[testId] = "alpha";
      await page.goto(`http://127.0.0.1:${server.address().port}/#/r/${testId}`);
      await page.locator(".j-watek-s:visible").getByText("Test 1812", { exact: true }).waitFor();
      await page.locator(".j-gora .j-tag:visible").waitFor();
      const kolejny = probny + " 2";
      await pole.fill(kolejny);
      await page.waitForTimeout(1150);
      assert.equal(await pole.inputValue(), kolejny);
      assert.ok(!wyslane.includes(kolejny));
      assert.ok(!await page.evaluate((s) => JSON.stringify(localStorage).includes(s), kolejny));
    }
    assert.deepEqual(bledy, []);
  } catch (e) {
    console.error(lang, pierwsza, pobrania, bledy, (await page.locator("body").innerText()).slice(-300));
    throw e;
  } finally {
    if (wyscig && process.env.SLAD) await page.context().tracing.stop({ path: `${process.env.SLAD}-${lang}.zip` });
    await page.close(); server.closeAllConnections(); server.close();
  }
}
(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROMIUM || "/usr/bin/chromium" });
  try {
    if (process.argv.includes("--wybor")) {
      for (const lang of ["pl", "en"]) {
        try { await proba(browser, lang, "wybor", false); } catch (e) { console.error(e); process.exitCode = 1; }
      }
      return;
    }
    for (const lang of ["pl", "en"]) for (const co of ["model", "wysilek"]) for (const telefon of process.argv.includes("--desktop") ? [false] : [false, true]) {
      try { await proba(browser, lang, co, telefon); } catch (e) { console.error(e); process.exitCode = 1; }
    }
  } finally { await browser.close(); }
})();
