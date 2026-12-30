// Rozmowa i panel w Chromium: zbudowane pakiety (scripts/hqbuild.py) na React 19 jak w Hermesie, prawdziwe HTTP i SSE,
// a serwer rozmów oddaje stałe dane z opóźnieniem sieci. Dotyk mierzy przeglądarka: od wciśnięcia do klatki z treścią.
//   node tests/js/hq_czat_ui.test.cjs                        zachowanie i progi (pl i en, telefon i komputer)
//   node tests/js/hq_czat_ui.test.cjs --pomiar plik.json [--katalog inne/drzewo]   te same dane i dotknięcia, same czasy
//   node tests/js/hq_czat_ui.test.cjs --hermes web_dist                            wejście lekkie i pełne na prawdziwym pakiecie Hermesa
// NODE_PATH: react@19 react-dom@19 playwright-core; CHROME: ścieżka Chromium; PYTHON: interpreter z hqbuild.
"use strict";
const fs = require("node:fs"), os = require("node:os"), path = require("node:path"), http = require("node:http");
const { execFileSync } = require("node:child_process"), assert = require("node:assert/strict");
const { chromium } = require("playwright-core");

const arg = (n) => { const i = process.argv.indexOf(n); return i > 0 ? process.argv[i + 1] : null; };
const DIST = arg("--hermes");     // web_dist prawdziwego Hermesa: czas wejścia lekkiego i pełnego (startNaPrawdziwym)
const KATALOG = path.resolve(arg("--katalog") || path.join(__dirname, "../..")), POMIAR = arg("--pomiar"), ZRZUT = arg("--zrzut");
const SIEC_MS = 60, PROG = { model: 300, wysilek: 300, krok: 300, plik: 300, ustawienia: 300, powrot: 500, krokWDlugiej: 150 };

// ------------------------------------------------------------------------------------------------ strona
// React 19 nie ma gotowego pliku dla przeglądarki: sklejamy jego moduły z małym `require`
let MODUL_REACTA;                 // to samo w kształcie pakietu z buildu Hermesa: funkcje zwracające `….exports`
const REACT = (() => {
  const plik = (m, p) => fs.readFileSync(path.join(path.dirname(require.resolve(`${m}/package.json`)), p), "utf8");
  const moduly = { react: plik("react", "cjs/react.production.js"), "react-dom": plik("react-dom", "cjs/react-dom.production.js"),
    scheduler: plik("scheduler", "cjs/scheduler.production.js"), "react-dom/client": plik("react-dom", "cjs/react-dom-client.production.js") };
  MODUL_REACTA = `const cjs = (e, t) => () => (t || (e((t = { exports: {} }).exports, t), e = null), t.exports);
${Object.entries(moduly).map(([n, k], i) => `const m${i} = cjs((exports, module) => {${k}\n});`).join("\n")}
const require = (n) => ({${Object.keys(moduly).map((n, i) => `${JSON.stringify(n)}: m${i}`).join(", ")}})[n]();
export const a = 1, ${Object.keys(moduly).map((_, i) => `r${i} = m${i}`).join(", ")};`;
  return `(() => { const M = {}, K = {${Object.entries(moduly).map(([n, k]) => `${JSON.stringify(n)}: (module, exports, require) => {${k}\n}`).join(",")}};
const wez = (n) => { if (!M[n]) { M[n] = { exports: {} }; K[n](M[n], M[n].exports, wez); } return M[n].exports; };
window.React = wez("react"); window.ReactDOM = wez("react-dom/client"); })();`;
})();
// strona dashboardu Hermesa w kształcie z jego buildu: moduł startowy, React w osobnym pakiecie, arkusz i krój z sieci
const HERMES = `<!doctype html>
<html lang="pl">
  <head>
    <meta charset="UTF-8" /><meta name="viewport" content="width=device-width, initial-scale=1" />
    <title>Jarvo</title>
    <link rel="preconnect" href="https://fonts.googleapis.com" />
    <script type="module" crossorigin src="/assets/index-Cmn-t024124.js"></script>
    <link rel="modulepreload" crossorigin href="/assets/react-vendor-CZ3.js">
    <link rel="stylesheet" crossorigin href="/assets/index-bw.css">
  </head>
  <body>
    <script id="jarvo-powloka-js">
@@POWLOKA@@
</script>
    <div id="root"></div>
  </body>
</html>
`;
const ZASOBY = fs.mkdtempSync(path.join(os.tmpdir(), "jarvo-czat-"));
const [RDZEN, STYL, START_JS = "", LEKKA = "", LOADER = ""] = JSON.parse(execFileSync(process.env.PYTHON || "python3", ["-c",
  `import sys, json, pathlib; sys.path[:0] = ["scripts", "branding"]; import hqbuild
z = pathlib.Path(sys.argv[1]); wynik = [*hqbuild.zapisz_pakiety(z)]
if hasattr(hqbuild, "start_js"):
    import patch_dashboard
    s = z / "index.html"
    s.write_text(sys.argv[2].replace("@@POWLOKA@@", pathlib.Path("branding/powloka.js").read_text(encoding="utf-8")), encoding="utf-8")
    assert patch_dashboard.patch_lekki(s)
    wynik += [hqbuild.start_js(z, *wynik), s.read_text(encoding="utf-8"), hqbuild.loader_js(*wynik)]
print(json.dumps(wynik))`, ZASOBY, DIST ? fs.readFileSync(path.join(DIST, "index.html"), "utf8") : HERMES],
{ cwd: KATALOG, encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] }).trim().split("\n").at(-1));
const START = `window.__HERMES_PLUGIN_SDK__ = { React, hooks: React, fetchJSON: (u, i) => fetch(u, i).then((r) => r.json()) };`;
const dokument = (lang) => `<!doctype html><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1">
<link rel="stylesheet" href="/zasoby/${STYL}"><div id="root"></div><script src="/react.js"></script>
<script>localStorage.setItem("hermes-locale", ${JSON.stringify(lang)}); ${START}</script><script src="/zasoby/${RDZEN}"></script><script>ReactDOM.createRoot(document.querySelector("#root")).render(React.createElement(window.__JARVO_APP__.App));</script>`;

// ------------------------------------------------------------------------------------------------ dane
const A = "w_" + "a".repeat(21), B = "w_" + "b".repeat(21), K = "w_" + "c".repeat(21), T0 = 1798000000;
function dane(pl) {
  const S = (a, b) => (pl ? a : b);
  const agent = (i, tekst, x = {}) => ({ id: `m${i}`, rodzaj: "agent", agent: "jarvo", ts: T0 + i, tekst, kroki: [], pliki: [], przebieg_id: `p${i}`, przebiegi: [`p${i}`], ...x });
  const krok = (n) => ({ ts: T0 + 1010 + n, narzedzie: "terminal", ikona: "terminal", verb: S("terminal", "terminal"), verb_en: "terminal", detail: `ls katalog-${n}`, czas_ms: 400, ref: `h:jarvo:rozmowa:k${n}` });
  const osA = Array.from({ length: 1019 }, (_, i) => agent(i, i % 7 === 3
    ? `${S("Wpis", "Entry")} ${i}\n\n| ${S("Miasto", "City")} | ${S("Kwota", "Amount")} |\n|---|---|\n| Gdynia | ${i} zł |\n\n- ${S("punkt pierwszy", "first point")}\n- ${S("punkt drugi", "second point")}`
    : `${S("Historia", "History")} ${i}. ${"abc ".repeat(20 + (i * 13) % 70)}`));
  osA.push(agent(1019, S("Raport jest w pliku.", "The report is in the file."), {
    kroki: Array.from({ length: 12 }, (_, n) => krok(n)), pliki: [{ path: "/opt/data/jarvo/raport.md", name: "raport.md", kind: "text", size: 2048 }] }));
  const cytat = S("Kwiaty sprzedają się najlepiej w piątek po południu.", "Flowers sell best on Friday afternoon."), dopisek = S("zamów więcej tulipanów", "order more tulips");
  const obraz = (n) => ({ path: `/opt/data/jarvo/o${n}.png`, name: `o${n}.png`, kind: "image", size: 900 });
  const zlecenie = (id, tytul) => ({ id: `z_${id}`, rodzaj: "przekazanie", agent: "jarvo", ts: T0 + 20, przebieg_id: "t1", karta: { task_id: id, tytul, agent: "jarvo-web" } });
  const osB = [
    { id: "e1", rodzaj: "wlasciciel", ts: T0 + 1, tekst: S("Sprawdź sprzedaż", "Check the sales"), wpis: { id: "e1", seq: 1, rodzaj: "wlasciciel", utworzony_at: T0 + 1, dane: {} } },
    { id: "e2", rodzaj: "wlasciciel", ts: T0 + 3, tekst: `${cytat} ${dopisek}`, wpis: { id: "e2", seq: 2, rodzaj: "wlasciciel", utworzony_at: T0 + 3,
      dane: { cytaty: [{ od: 0, do: cytat.length, kto: "Web", kiedy: T0 }], wlasne: dopisek } } },
    agent(1, S("Zlecam dwie rzeczy.", "Handing off two things."), { id: "a1", ts: T0 + 19, przebieg_id: "t1", przebiegi: ["t1"], kroki: [{ ...krok(1), narzedzie: "delegate_task" }], pliki: [obraz(1), obraz(2), obraz(3)] }),
    zlecenie("t_0001", S("Strona sklepu", "Shop page")), zlecenie("t_0002", S("Cennik", "Price list"))];
  const stop = { id: "p_stop", watek_id: B, wpis_id: "e1", agent: "jarvo", rola: "rozmowa", stan: "zatrzymane", powod: "", utworzony_at: T0 + 1, zakonczony_at: T0 + 2, mozna_ponowic: false };
  return { S, agent, krok, osie: { [A]: osA, [B]: osB, [K]: [agent(1, "Kernel")] }, zatrzymane: { [B]: [stop] }, cytat, dopisek, krokTekst: S("wynik kroku siódmego", "result of step seven"), plikTekst: S("Treść raportu z pliku", "The report text from the file") };
}

async function swiat(browser, lang, telefon, siec = SIEC_MS) {
  const d = dane(lang === "pl"), { S } = d, pobrane = [], bledy = [], ponowione = [];
  const watki = [[A, "Jarvo", 1020], [B, "Jarvo B", 30], [K, "Kernel", 5]].map(([id, tytul, n]) => ({ id, tytul, koordynator: "jarvo", aktywnosc_at: T0 + n, nieprzeczytane: 0 }));
  const rozmowcy = [["f:jarvo", "Jarvo", A, "jarvo", "hermes", 1020], ["f:web", "Web", B, "jarvo-web", "hermes", 30], ["f:kernel", "Kernel", K, "jarvo-kernel", "hermes", 5]]
    .map(([klucz, nazwa, watek_id, cel, zaplecze, n], i) => ({ klucz, nazwa, nazwa_en: "", watek_id, cel, zaplecze, stan: "wolny", kolejnosc: i, aktywnosc_at: T0 + n, nieprzeczytane: 0, inne: 0, podglad: "" }));
  const licznik = { model: "alpha", dostawca: "test", wysilek: "low", poziomy: ["off", "low", "high"], zaplecze: "hermes" };
  let sse, nr = 1, awaria = null;
  const server = http.createServer(async (req, res) => {
    const u = new URL(req.url, "http://x"), p = u.pathname, q = u.searchParams, co = p.split("/").at(-1);
    const wyslij = (typ, t, ms = siec) => setTimeout(() => { res.setHeader("Content-Type", `${typ}; charset=utf-8`); res.end(t); }, ms);
    const json = (x, ms) => wyslij("application/json", JSON.stringify(x), ms);
    if (awaria && awaria.test(p)) { pobrane.push(`awaria ${p}`); return req.socket.destroy(); }
    if (p === "/") return wyslij("text/html", dokument(lang), 0);
    if (p === "/jarvo" || p === "/sessions") pobrane.push(`strona ${p}${u.search}`);
    if (p === "/jarvo" || p === "/sessions") return wyslij("text/html", LEKKA.replace("</head>", `<script>window.__HERMES_BASE_PATH__="";window.__HERMES_AUTH_REQUIRED__=false;${q.get("bezklucza") ? "" : 'window.__HERMES_SESSION_TOKEN__="proba";'}</script></head>`), 0);
    if (p.startsWith("/assets/")) {
      pobrane.push(p);
      if (DIST) return wyslij(p.endsWith(".css") ? "text/css" : "application/javascript", fs.readFileSync(path.join(DIST, "assets", path.basename(p))));
      return p.includes("react-vendor") ? wyslij("application/javascript", MODUL_REACTA) : wyslij(p.endsWith(".css") ? "text/css" : "application/javascript", p.endsWith(".css") ? "" : "window.__PELNY__ = true;");
    }
    const hermes = { "/api/profiles": { profiles: [{ name: "default", is_default: true }] }, "/api/profiles/active": { active: "default", current: "default" },
      "/api/dashboard/themes": { themes: [], active: "default" }, "/api/dashboard/font": { font: "" }, "/api/status": { version: "1.0.8", gateway_running: true } }[p];
    if (hermes) return json(hermes);
    if (p === "/api/dashboard/plugins") return json([JSON.parse(fs.readFileSync(path.join(KATALOG, "hq/plugin/manifest.json"), "utf8"))]);
    if (p === "/dashboard-plugins/jarvo-hq/dist/index.js") return wyslij("application/javascript", LOADER);
    if (p === "/dashboard-plugins/jarvo-hq/dist/start.js") return wyslij("application/javascript", START_JS);
    if (p === "/react.js") return wyslij("application/javascript", REACT, 0);
    if (p.startsWith("/zasoby/") || p.startsWith("/dashboard-plugins/jarvo-hq/dist/zasoby/")) {
      const plik = path.join(ZASOBY, path.basename(p));
      if (!fs.existsSync(plik)) { res.statusCode = 404; return res.end(); }
      return wyslij(p.endsWith(".css") ? "text/css" : "application/javascript", fs.readFileSync(plik), p.includes("app-rdzen") ? 0 : siec);
    }
    if (co === "strumien") {
      sse = res;
      res.writeHead(200, { "Content-Type": "text/event-stream" });
      return res.write(`event: hello\ndata: ${JSON.stringify({ epoka: "e", kursor: "e.1" })}\n\n`);
    }
    pobrane.push(`${req.method} ${p.replace(/^\/api\/plugins\/jarvo-hq/, "")}${u.search}`);
    if (co === "app") return json({ gotowosc: { brama: "ok" }, wlasciciel: { imie: "Ada" }, profil_wlasciciela: true, agenci: [{ name: "jarvo", nazwa: "Jarvo" }, { name: "jarvo-web", nazwa: "Web" }, { name: "jarvo-kernel", nazwa: "Kernel" }], rozmowcy, aplikacje: [] });
    if (co === "rozmowy" && req.method === "GET") return json({ watki: q.get("filtr") === "archiwum" ? [{ ...watki[2], id: "w_" + "d".repeat(21), tytul: S("Stara sprawa", "Old matter"), archiwum: true }] : watki });
    if (co === "karty") return json({ karty: { t_0001: { task_id: "t_0001", agent: "jarvo-web", tytul: S("Strona sklepu", "Shop page"), etap: d.koniec ? "gotowe" : "pracuje", od: T0 }, t_0002: { task_id: "t_0002", agent: "jarvo-web", tytul: S("Cennik", "Price list"), etap: "gotowe", od: T0, koniec: T0 + 60, podsumowanie: "OK" } } });
    if (p.endsWith("/podagenci/deleg_12345678/0")) return json({ linie: [S("Odczytuję wyniki", "Reading the results")] });
    if (co === "podagenci") return json({ delegacje: p.includes(B) ? [{ watek_id: B, id: "deleg_12345678", przebieg_id: "t1", start: T0 + 1,
      koniec: !!d.koniec, zadania: [{ nr: 0, etykieta: "Atlas", cel: S("Pomiar", "Measurement"),
        stan: d.koniec ? "completed" : "running", koniec: !!d.koniec, narzedzia: 3 }] }] : [] });
    if (co === "ponow") { ponowione.push(p); return json({ przebieg: {} }); }
    if (co === "file" || co === "plik") return p.includes("raport") || (q.get("path") || "").includes("raport") ? wyslij("text/plain", `# ${d.plikTekst}`)
      : wyslij("image/svg+xml", `<svg xmlns="http://www.w3.org/2000/svg" width="320" height="200"><rect width="320" height="200" fill="#${(q.get("path") || "").includes("o1") ? "a33" : "373"}"/></svg>`);
    const w = watki.find((x) => p.includes(x.id));
    if (!w) return json({});
    if (co === w.id) return json({ watek: { ...w, czlonkowie: [], przebiegi_do_ponowienia: [] }, przebiegi: [] });
    if (co === "licznik") return json({ licznik });
    if (co === "opcje") return json({ opcje: { ...licznik, grupy: [{ slug: "test", nazwa: "Test" }], modele: ["alpha", "beta"].map((m) => ({ model: m, provider: "test", grupa: "test", nazwa: m.toUpperCase(), biezacy: m === "alpha" })) } }, siec * 3);
    if (co === "krok") return json({ krok: { narzedzie: "terminal", argumenty: [{ klucz: "command", wartosc: "ls" }], wynik: d.krokTekst, gotowy: true, linie: 1 } });
    if (co === "os") {
      const o = d.osie[w.id], limit = 80, doIdx = Number(q.get("przed")) || o.length, od = q.has("po") ? Number(q.get("po")) : Math.max(0, doIdx - limit);
      const cz = o.slice(od, Math.min(doIdx, od + limit));
      return json({ pozycje: cz, po: String(q.has("przed") ? o.length : od + cz.length), przed: od > 0 ? String(od) : null, ponowione: [], do_ponowienia: [], ...(d.zatrzymane[w.id] && !q.has("po") ? { zatrzymane: d.zatrzymane[w.id] } : {}) }, siec);
    }
    return json({});
  });
  await new Promise((ok) => server.listen(0, "127.0.0.1", ok));
  const context = await browser.newContext({ viewport: telefon ? { width: 390, height: 844 } : { width: 1280, height: 800 }, hasTouch: true, isMobile: telefon, deviceScaleFactor: telefon ? 2 : 1 });
  const page = await context.newPage();
  page.setDefaultTimeout(6000);
  page.on("pageerror", (e) => bledy.push(e.message));
  if (telefon) await (await context.newCDPSession(page)).send("Emulation.setCPUThrottlingRate", { rate: 4 });
  const zdarzenie = (typ, x) => sse.write(`id: e.${++nr}\nevent: ${typ}\ndata: ${JSON.stringify(x)}\n\n`);
  // czas od wciśnięcia do klatki, w której wybrana treść jest na ekranie
  const widac = `(sel, tekst) => [...document.querySelectorAll(sel)].some((el) => { if (tekst && !el.textContent.includes(tekst)) return false;
    const r = el.getBoundingClientRect(), x = r.left + Math.min(r.width / 2, 40), y = r.top + Math.min(r.height / 2, 12), cel = r.width && r.height && document.elementFromPoint(x, y);
    return !!cel && (el.contains(cel) || cel.contains(el)); })`;
  const dotknij = async (cel, sel, tekst = "") => {
    const el = typeof cel === "string" ? page.locator(cel).first() : cel;
    await el.waitFor();
    const r = await el.evaluate((x) => { x.scrollIntoView({ block: "nearest" }); const b = x.getBoundingClientRect(); return { x: b.left + b.width / 2, y: b.top + b.height / 2 }; });
    await page.evaluate(`(() => { const widac = ${widac}; window.__czas = new Promise((ok) => addEventListener("pointerdown", () => { const t = performance.now();
      const klatka = () => widac(${JSON.stringify(sel)}, ${JSON.stringify(tekst)}) ? ok(Math.round(performance.now() - t)) : performance.now() - t > 5000 ? ok(-1) : requestAnimationFrame(klatka); requestAnimationFrame(klatka); }, { once: true, capture: true })); })()`);
    if (telefon) await page.touchscreen.tap(r.x, r.y); else await page.mouse.click(r.x, r.y);
    return page.evaluate(() => window.__czas);
  };
  const poCzasie = async (akcja, sel, tekst) => {
    await page.evaluate(`(() => { const widac = ${widac}; window.__od = null; window.__czas = new Promise((ok) => { const klatka = () => widac(${JSON.stringify(sel)}, ${JSON.stringify(tekst)}) ? ok(performance.timeOrigin + performance.now()) : requestAnimationFrame(klatka); requestAnimationFrame(klatka); }); })()`);
    const t = Date.now();
    akcja();
    return Math.round(await page.evaluate(() => window.__czas) - t);
  };
  return { d, S, page, context, bledy, pobrane, ponowione, watki, rozmowcy, dotknij, poCzasie, zdarzenie, url: `http://127.0.0.1:${server.address().port}/`,
    psuj: (re) => { awaria = re; }, async zamknij() { await context.close(); server.closeAllConnections(); server.close(); } };
}
const rozmowca = (k) => `.j-rozm[data-rozmowca="${k}"]`, dymek = (id) => `[data-pozycja="${id}"]`;

async function pasek(s, telefon) {
  if (telefon && !(await s.page.locator(".j-uklad.is-wysuniety").count())) {
    await s.page.locator('[aria-controls="jarvo-pasek"]:visible').first().tap();
    await s.page.locator(".j-uklad.is-wysuniety").waitFor();
    await s.page.waitForTimeout(250);
  }
}

// ------------------------------------------------------------------------------------------------ te same dotknięcia dla obu drzew
async function czasy(browser, lang, telefon) {
  const s = await swiat(browser, lang, telefon), { S, d, page } = s, w = {};
  try {
    const t = Date.now();
    await page.goto(`${s.url}#/o/f:jarvo`);
    await page.locator(dymek("m1019")).first().waitFor();
    w.start = Date.now() - t;
    await page.waitForTimeout(POMIAR ? 2500 : 4000);         // spokojna chwila po starcie, jak przy czytaniu odpowiedzi
    w.model = await s.dotknij(".j-pig-w button", '.j-wm-m[aria-current="true"]');
    await page.keyboard.press("Escape");
    w.wysilek = await s.dotknij(".j-pig-w .is-zb", ".j-ww-suwak");
    await page.keyboard.press("Escape");
    const kroki = page.locator(`${dymek("m1019")} .j-kroki-b`).first();
    await kroki.click();
    w.krok = await s.dotknij(page.locator(`${dymek("m1019")} .j-kroki-l button.j-kroki-k`).last(), ".j-krok-sz pre", d.krokTekst);
    w.plik = await s.dotknij(".j-plik-otworz", ".j-podglad .j-md, .j-podglad pre, .j-podglad", d.plikTekst);
    await page.keyboard.press("Escape");
    // powrót do długiej rozmowy, w której w międzyczasie przyszła odpowiedź
    await pasek(s, telefon);
    w.innaRozmowa = await s.dotknij(rozmowca("f:kernel"), dymek("m1"), "Kernel");
    const nowa = S("Odpowiedź przyszła, gdy Cię nie było.", "The reply came while you were away.");
    d.osie[A].push(d.agent(1020, nowa));
    Object.assign(s.watki[0], { aktywnosc_at: T0 + 1021, podglad: nowa });
    s.zdarzenie("watek.zmiana", { watek: s.watki[0] });
    await page.waitForTimeout(400);
    await pasek(s, telefon);
    w.powrot = await s.dotknij(rozmowca("f:jarvo"), dymek("m1020"), nowa);
    await pasek(s, telefon);
    w.ustawienia = await s.dotknij('#jarvo-pasek a[href="#/ustawienia"]', ".j-sz-nav button[data-sekcja], .j-sz-p");
    await pasek(s, telefon);
    await s.dotknij(rozmowca("f:jarvo"), dymek("m1020"), nowa);
    // krok w długiej rozmowie: serwer daje znać, panel dociąga przyrost i rysuje
    for (let i = 0; i < 12; i++) { await page.locator(".j-watek-s:visible").evaluate((el) => { el.scrollTop = 0; }); await page.waitForTimeout(250); }
    w.pozycjiWDom = await page.locator("[data-pozycja]").count();
    await page.locator(".j-dodolu:visible").first().click().catch(() => {});
    await page.waitForTimeout(1200);
    const kroku = [];
    for (let i = 0; i < 5; i++) {
      const tekst = `${S("Krok na żywo", "Live step")} ${i}.`;
      d.osie[A].push(d.agent(1021 + i, tekst));
      kroku.push(await s.poCzasie(() => s.zdarzenie("watek.os", { watek_id: A }), dymek(`m${1021 + i}`), tekst));
    }
    w.krokWDlugiej = kroku.sort((a, b) => a - b)[2] - SIEC_MS;
    await pasek(s, telefon);
    w.ustawieniaPoHistorii = await s.dotknij('#jarvo-pasek a[href="#/ustawienia"]', ".j-sz-nav button[data-sekcja], .j-sz-p");
    w.bledy = s.bledy;
    return w;
  } catch (e) {
    console.error(lang, telefon ? "telefon" : "komputer", JSON.stringify(w), s.bledy, s.pobrane.slice(-6), (await page.locator("body").innerText()).slice(-400));
    throw e;
  } finally { await s.zamknij(); }
}

// ------------------------------------------------------------------------------------------------ zachowanie
async function zachowanie(browser, lang, telefon) {
  const s = await swiat(browser, lang, telefon), { S, d, page } = s;
  const skroluj = (n) => page.locator(".j-watek-s:visible").evaluate((el, y) => { el.scrollTop = y; }, n);
  const pakiet = Promise.withResolvers();
  let przechwycono = false;
  try {
    await page.route(/\/zasoby\/app-plik[^/]*\.js$/, async (r) => {
      przechwycono = true;
      await pakiet.promise;
      await r.continue();
    });
    d.osie[B].splice(2, 0, { id: "dolaczenie", rodzaj: "system", ts: T0 + 5, tekst: "Dołącza: Jarvo",
      wpis: { id: "dolaczenie", rodzaj: "system", dane: { typ: "dolaczyl", agent: "jarvo" } } });
    // Chromium może zacząć pobierać moduł przed load. Zwolnimy go dopiero po zmianie zdjęcia.
    await page.goto(`${s.url}#/o/f:web`, { waitUntil: "domcontentloaded" });
    await page.locator(".j-msg-sys.is-dolaczyl").getByText(S("Dołącza: Jarvo", "Jarvo joined the conversation"), { exact: true }).waitFor();
    // cytat wklejki osobno, pod nim słowa właściciela
    const e2 = page.locator('[data-wpis="e2"]');
    await e2.locator(".j-cytat").waitFor();
    assert.equal((await e2.locator(".j-cytat").innerText()).includes(d.cytat), true);
    assert.equal((await e2.innerText()).split(d.dopisek).length, 2, "dopisek raz, poza cytatem");
    // zatrzymana tura ma opis i nie ma „Ponów”, bo agent pracował po niej
    const urwana = page.locator('[data-przebieg="p_stop"]');
    await urwana.getByText(S("Zatrzymane", "Stopped")).waitFor();
    assert.equal(await urwana.getByRole("button", { name: S("Ponów", "Retry") }).count(), 0);
    // trzy zdjęcia w rzędzie, a otwarte przechodzi do następnego
    const rzad = page.locator(".j-rzad .j-rzad-o");
    assert.equal(await rzad.count(), 3);
    const gora = await rzad.evaluateAll((l) => l.map((x) => Math.round(x.getBoundingClientRect().top)));
    assert.equal(new Set(gora).size, 1, `zdjęcia w jednym rzędzie: ${gora}`);
    await rzad.first().click();
    const okno = page.getByRole("dialog");
    await okno.getByText("o1.png").first().waitFor();
    await page.keyboard.press("ArrowRight");
    await okno.getByText("o2.png").first().waitFor();
    pakiet.resolve();
    await page.waitForLoadState("load");
    await okno.getByRole("img", { name: "o2.png" }).waitFor();
    assert.ok(przechwycono, "próba musi zatrzymać ładowanie pakietu plików");
    await page.keyboard.press("ArrowRight");
    await okno.getByRole("img", { name: "o3.png" }).waitFor();
    await page.keyboard.press("ArrowLeft");
    await okno.getByRole("img", { name: "o2.png" }).waitFor();
    if (telefon) {
      // Syntetyczny touchend w DOM nie uruchamia gestu Wstecz przeglądarki.
      const adres = page.url(), cdp = await page.context().newCDPSession(page);
      for (const [nr, kierunek] of [[3, 1], [2, -1], [1, -1]]) {
        const r = await okno.locator(".j-podglad-t").boundingBox();
        const x = r.x + r.width / 2, y = r.y + r.height / 2;
        for (const [type, dx] of [["touchStart", 72], ["touchMove", 10], ["touchMove", -72], ["touchEnd", null]]) {
          await cdp.send("Input.dispatchTouchEvent", { type, touchPoints: dx === null ? [] : [{ x: x + dx * kierunek, y, id: 0 }] });
        }
        await okno.getByRole("img", { name: `o${nr}.png` }).waitFor();
        assert.equal(page.url(), adres, "gest galerii opuścił rozmowę");
      }
      await cdp.detach();
    }
    await page.keyboard.press("Escape");
    const zespol = page.locator(".j-os [data-zespol]"), prace = page.locator(".j-dok > .j-po.is-zadania");
    await zespol.getByText(S("1 zadanie: 1 gotowe", "1 task: 1 done")).waitFor();
    await prace.getByText(S("2 zadania", "2 tasks"), { exact: true }).waitFor();
    assert.equal(await zespol.getByText(S("Strona sklepu", "Shop page")).count(), 0);
    await prace.locator(".j-po-g").tap();
    const karta = prace.locator("button.j-po-w").filter({ hasText: S("Strona sklepu", "Shop page") });
    await karta.tap();
    await prace.locator('[data-karta="t_0001"]').waitFor();
    await prace.locator("button.j-po-w").filter({ hasText: "Atlas" }).tap();
    await prace.getByText(S("Odczytuję wyniki", "Reading the results")).waitFor();
    if (ZRZUT) await page.screenshot({ path: ZRZUT.replace(".png", `-prace-${lang}-${telefon ? "telefon" : "desktop"}.png`) });
    await prace.locator(".j-po-g").tap();
    for (let i = 0; i < 30; i++) d.osie[B].push({ ...d.agent(100 + i, `${S("Dalej", "Next")} ${i}`), id: `n${i}`, ts: T0 + 100 + i });
    s.zdarzenie("watek.os", { watek_id: B });
    await page.locator(dymek("n29")).waitFor();
    for (const y of [0, 1e6]) {
      await skroluj(y);
      assert.ok(await prace.evaluate((el) => {
        const r = el.getBoundingClientRect(), pole = el.parentElement.querySelector("[data-kompozytor]").getBoundingClientRect();
        return r.top >= 0 && r.bottom <= pole.top && r.bottom <= innerHeight && el.contains(document.elementFromPoint(r.left + 20, r.top + r.height / 2));
      }), "praca pozostaje pod palcem nad polem pisania");
    }
    d.koniec = true;
    s.zdarzenie("watek.os", { watek_id: B });
    await prace.waitFor({ state: "detached" });
    await skroluj(0);
    await zespol.getByText(S("3 zadania: 3 gotowe", "3 tasks: 3 done")).waitFor();
    // wysłanie z miejsca wyżej nie zabiera na dół
    await skroluj(0);
    await page.waitForTimeout(150);
    const pole = page.locator("[data-kompozytor]").locator("visible=true").first();
    await pole.fill(S("dopisek z góry", "note from above"));
    const dol = page.locator(".j-dodolu:visible");
    await dol.waitFor();
    const [skok, czytane, wpis] = await Promise.all([dol, page.locator(".j-watek-s:visible"), pole].map((e) => e.boundingBox()));
    assert.ok(skok.y >= czytane.y + czytane.height - 1 && skok.x >= wpis.x + wpis.width - 1,
      "przycisk przewijania jest poza tekstem odpowiedzi i szkicem");
    const y0 = await page.locator(".j-watek-s:visible").evaluate((el) => el.scrollTop);
    await pole.press("Enter");
    await page.waitForTimeout(500);
    assert.ok(Math.abs(await page.locator(".j-watek-s:visible").evaluate((el) => el.scrollTop) - y0) <= 1, "widok nie skacze po wysłaniu");
    assert.deepEqual(s.bledy, []);
    console.log(JSON.stringify({ lang, telefon, zachowanie: "ok" }));
  } catch (e) {
    console.error(lang, telefon ? "telefon" : "komputer", s.bledy, s.pobrane.slice(-8), (await page.locator("body").innerText()).slice(-600));
    if (ZRZUT) await page.screenshot({ path: ZRZUT }).catch(() => {});
    throw e;
  } finally { pakiet.resolve(); await s.zamknij(); }
}

async function dlugiSzkic(browser, lang) {
  const s = await swiat(browser, lang, true), { d, page } = s;
  try {
    d.osie[A].splice(1011, 3, ...d.osie[B].slice(2).map((w, i) => ({ ...w, ts: T0 + 1011 + i, pliki: [] })));
    await page.goto(`${s.url}#/o/f:jarvo`);
    await page.locator(dymek("m1019")).waitFor();
    await page.locator(".j-dok > .j-po.is-zadania .j-po-g").waitFor();
    const pole = page.locator(".j-komp-pole:visible"), watek = page.locator(".j-watek-s:visible");
    const tekst = Array.from({ length: 7 }, (_, i) => `${i + 1} 1234567890 1234567890 1234567890`).join("\n") + " END";
    await pole.tap();
    await page.keyboard.insertText(tekst.slice(0, -4));
    await page.keyboard.type(" END");
    await pole.press("PageUp");
    await page.locator(".j-dodolu:visible").waitFor();
    await page.locator(".j-dok > .j-po.is-zadania .j-po-g").waitFor();
    await page.waitForFunction(() => {
      const p = document.activeElement;
      return p.matches("textarea") && p.scrollHeight > p.clientHeight && p.scrollHeight - p.clientHeight - p.scrollTop < 2;
    });
    assert.equal(await pole.evaluate((p) => p.selectionStart), tekst.length);
    await page.keyboard.press("Shift+ArrowLeft");
    await page.setViewportSize({ width: 390, height: 320 });
    await page.waitForFunction(() => document.documentElement.hasAttribute("data-klawiatura"));
    assert.ok((await watek.boundingBox()).height >= 44, "widać rozmowę nad szkicem");
    const wyslij = await page.locator(".j-wyslij:visible").boundingBox();
    assert.ok(wyslij.height >= 44 && wyslij.y + wyslij.height <= 320, "całe Wyślij nad klawiaturą");
    await page.waitForFunction(() => {
      const p = document.activeElement;
      return p.matches("textarea") && p.scrollHeight - p.clientHeight - p.scrollTop < 2;
    });
    assert.deepEqual(await pole.evaluate((p) => [p.value, p.selectionStart, p.selectionEnd]), [tekst, tekst.length - 1, tekst.length]);
    if (ZRZUT) await page.screenshot({ path: ZRZUT.replace(".png", `-klawiatura-${lang}.png`) });
    await pole.press("Control+Home");
    // Chromium przewija do kursora, nie do górnego brzegu wewnętrznego odstępu pola.
    const poczatek = () => page.waitForFunction(() => {
      const p = document.activeElement, css = getComputedStyle(p);
      const goraLiter = parseFloat(css.paddingTop) + (parseFloat(css.lineHeight) - parseFloat(css.fontSize)) / 2;
      return p.matches("textarea") && p.selectionStart === 0 && p.selectionEnd === 0 && p.scrollTop <= goraLiter;
    });
    await poczatek();
    await page.setViewportSize({ width: 390, height: 844 });
    await page.waitForFunction(() => !document.documentElement.hasAttribute("data-klawiatura"));
    await poczatek();
    assert.equal(await pole.inputValue(), tekst);
    assert.deepEqual(s.bledy, []);
    console.log(JSON.stringify({ lang, dlugiSzkic: "ok" }));
  } finally { await s.zamknij(); }
}

// pakiet, który nie doszedł: przycisk „Spróbuj ponownie” wczytuje widok bez odświeżania strony
async function ponowPakiet(browser, lang) {
  const s = await swiat(browser, lang, false), { S, page } = s;
  try {
    let odetnij = true;
    await page.route(/\/zasoby\/app-ustawienia/, (r) => (odetnij ? r.abort() : r.continue()));
    await page.goto(`${s.url}#/ustawienia`);
    const blad = page.locator("[data-blad-widoku]");
    await blad.waitFor();
    odetnij = false;
    await blad.getByRole("button", { name: S("Spróbuj ponownie", "Try again") }).click();
    await page.locator(".j-sz-nav button[data-sekcja]").first().waitFor();
    console.log(JSON.stringify({ lang, ponowPakiet: "ok" }));
  } finally { await s.zamknij(); }
}

// /jarvo bez pakietu dashboardu Hermesa: rozmowa z adresu, każde pytanie startu raz, a awaria i inne strony z pełnym
async function lekkiStart(browser, lang) {
  const s = await swiat(browser, lang, true), { page, pobrane } = s;
  const pelny = () => page.evaluate(() => !!window.__PELNY__), ile = (re) => pobrane.filter((u) => re.test(u)).length;
  try {
    await page.addInitScript((j) => localStorage.setItem("hermes-locale", j), lang);
    const t = Date.now();
    await page.goto(`${s.url}jarvo#/o/f:jarvo`);
    await page.locator(dymek("m1019")).waitFor();
    const ms = Date.now() - t;
    assert.equal(await page.evaluate(() => document.documentElement.lang), lang);
    assert.equal(await page.locator("[data-kompozytor]:visible").getAttribute("placeholder"), s.S("Napisz wiadomość…", "Write a message…"));
    await page.waitForTimeout(1200);
    assert.equal(await pelny(), false);
    assert.equal(ile(/^\/assets\/index/), 0, "pakiet Hermesa zostaje na serwerze");
    // odpowiedź ze startu i jedno odświeżenie po połączeniu strumienia; oś dopytuje już tylko o nowe pozycje
    for (const u of ["app", "rozmowy\\?filtr=rozmowy&limit=50", `rozmowy/${A}`]) assert.equal(ile(new RegExp(`^GET /${u}$`)), 2, u);
    assert.equal(ile(new RegExp(`^GET /rozmowy/${A}/os$`)), 1);
    assert.equal(ile(new RegExp(`^GET /rozmowy/${A}/opcje$`)), 1);
    assert.deepEqual(s.bledy, []);
    await page.goto(`${s.url}sessions`);
    assert.equal(await pelny(), true);
    await page.goto(`${s.url}jarvo?pelny=1#/o/f:jarvo`);
    assert.equal(await pelny(), true);
    // bez tokenu sesji wpuszcza (albo odmawia) Hermes, nie lekki start
    await page.goto(`${s.url}jarvo?bezklucza=1#/o/f:jarvo`);
    assert.deepEqual(await page.evaluate(() => [!!window.__PELNY__, !!window.__JARVO_START__]), [true, false]);
    // zerwane połączenie w każdym miejscu startu: jedno przejście na pełny panel, z rozmową z adresu
    const otworz = async (re) => {
      s.psuj(re);
      await page.goto("about:blank");
      pobrane.length = 0;
      await page.goto(`${s.url}jarvo#/o/f:jarvo`);
    };
    const strony = () => pobrane.filter((u) => u.startsWith("strona "));
    for (const re of [/start\.js$/, /react-vendor/, /app-rdzen.*\.js$/, /app-rdzen.*\.css$/]) {
      await otworz(re);
      await page.waitForURL(`${s.url}jarvo?pelny=1#/o/f:jarvo`);
      await page.waitForFunction(() => window.__PELNY__);
      assert.deepEqual(strony(), ["strona /jarvo", "strona /jarvo?pelny=1"], String(re));
    }
    // nie ma też pełnego panelu: adres z rozmową zostaje, strona nie krąży
    await otworz(/start\.js$|^\/assets\//);
    await page.waitForURL(`${s.url}jarvo?pelny=1#/o/f:jarvo`);
    await page.waitForTimeout(8500);
    assert.deepEqual(strony(), ["strona /jarvo", "strona /jarvo?pelny=1"]);
    assert.equal(page.url(), `${s.url}jarvo?pelny=1#/o/f:jarvo`);
    // milczą same dane: aplikacja stoi i mówi o tym sama, bez przejścia; po powrocie sieci wczytuje rozmowę
    await otworz(/^\/api\//);
    await page.locator(".jarvo-app").waitFor();
    await page.waitForTimeout(8500);
    assert.deepEqual(strony(), ["strona /jarvo"]);
    assert.equal(page.url(), `${s.url}jarvo#/o/f:jarvo`);
    s.psuj(null);
    await page.reload();
    await page.locator(dymek("m1019")).waitFor();
    // ramka na stronie z innego pochodzenia: ani lekkiego startu, ani zapytań o dane
    await page.goto("about:blank");
    pobrane.length = 0;
    await page.goto(s.url.replace("127.0.0.1", "localhost") + "assets/obca.css");
    await page.evaluate((u) => { const r = document.createElement("iframe"); r.src = u; document.body.append(r); }, `${s.url}jarvo#/o/f:jarvo`);
    await page.waitForTimeout(1500);
    const ramka = page.frames().find((f) => f.url().includes("/jarvo"));
    assert.equal(await ramka.evaluate(() => document.documentElement.hasAttribute("data-jarvo-zablokuj") && !window.__JARVO_START__), true);
    assert.equal(ile(/^GET \/(app|rozmowy|podpowiedzi)/), 0);
    console.log(JSON.stringify({ lang, lekkiStart: ms }));
  } catch (e) {
    console.error(s.bledy, pobrane.slice(-14), page.url());
    throw e;
  } finally { await s.zamknij(); }
}

// Prawdziwy pakiet Hermesa: ta sama rozmowa z adresu przez lekki start i przez pełny dashboard, na przemian
async function startNaPrawdziwym(browser, telefon) {
  const wynik = { telefon, lekki: [], pelny: [] };
  for (let i = 0; i < 5; i++) for (const [jak, q] of [["lekki", ""], ["pelny", "?pelny=1"]]) {
    const s = await swiat(browser, i % 2 ? "en" : "pl", telefon), { page } = s;
    let bajty = 0;
    page.on("response", async (r) => { if (/\/(assets|dashboard-plugins)\//.test(r.url())) bajty += (await r.body().catch(() => "")).length; });
    try {
      const t = Date.now();
      await page.goto(`${s.url}jarvo${q}#/o/f:jarvo`);
      await page.locator(dymek("m1019")).waitFor({ timeout: 30000 });
      wynik[jak].push(Date.now() - t);
      assert.equal(await page.evaluate(() => !!window.__JARVO_START__), jak === "lekki");
      if (ZRZUT && !i) { await page.waitForTimeout(1500); await page.screenshot({ path: ZRZUT.replace(".png", `-${jak}${telefon ? "-telefon" : ""}.png`) }); }
      wynik[`${jak}_kB`] = Math.round(bajty / 1024);
      wynik[`${jak}_styl`] = await page.evaluate(() => { const o = (e) => { const k = getComputedStyle(e), r = e.getBoundingClientRect(); return [k.fontSize, k.lineHeight, k.fontFamily.slice(0, 40), Math.round(r.width), Math.round(r.height)].join("|"); };
        return [".j-dymek", "[data-kompozytor]", "[data-pozycja]"].map((q) => [...document.querySelectorAll(q)].at(-1)).filter(Boolean).map(o); });
    } catch (e) {
      console.error(jak, page.url(), s.bledy.slice(0, 5), s.pobrane.slice(-25), await page.evaluate(() => document.body.innerText.slice(0, 600)));
      throw e;
    } finally { await s.zamknij(); }
  }
  console.log(JSON.stringify(wynik));
  assert.deepEqual(wynik.lekki_styl, wynik.pelny_styl, "ten sam wygląd na obu wejściach");
}

(async () => {
  const browser = await chromium.launch({ executablePath: process.env.CHROME || "/usr/bin/chromium" });
  const wyniki = [], proba = async (nazwa, f) => { try { return await f(); } catch (e) { console.error(`BŁĄD: ${nazwa}\n${e.stack}`); process.exitCode = 1; return null; } };
  try {
    if (DIST) for (const telefon of [false, true]) await proba("startNaPrawdziwym", () => startNaPrawdziwym(browser, telefon));
    else for (const telefon of [false, true]) for (const lang of ["pl", "en"]) {
      if (POMIAR) {
        const w = await proba("czasy", () => czasy(browser, lang, telefon));
        if (w) { wyniki.push({ lang, telefon, obciazenie: Number(os.loadavg()[0].toFixed(1)), ...w }); console.log(JSON.stringify(wyniki.at(-1))); }
        continue;
      }
      await proba(`progi ${lang} ${telefon ? "telefon" : "komputer"}`, async () => {
        const w = await czasy(browser, lang, telefon);
        console.log(JSON.stringify({ lang, telefon, obciazenie: Number(os.loadavg()[0].toFixed(1)), ...w }));
        assert.deepEqual(w.bledy, []);
        const zle = Object.keys(PROG).filter((k) => !(w[k] >= 0 && w[k] <= PROG[k])).map((k) => `${k}: ${w[k]} ms, próg ${PROG[k]}`);
        assert.deepEqual(zle, []);
      });
      await proba("zachowanie", () => zachowanie(browser, lang, telefon));
    }
    if (!POMIAR && !DIST) for (const lang of ["pl", "en"]) {
      await proba("dlugiSzkic", () => dlugiSzkic(browser, lang));
      await proba("ponowPakiet", () => ponowPakiet(browser, lang));
      await proba("lekkiStart", () => lekkiStart(browser, lang));
    }
    if (POMIAR) fs.writeFileSync(POMIAR, JSON.stringify(wyniki, null, 1));
  } finally { await browser.close(); fs.rmSync(ZASOBY, { recursive: true, force: true }); }
})();
