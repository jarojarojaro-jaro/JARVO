// Telefon Operatora. Uruchomienie na InstaBox: scripts/szybkosc-panelu.sh.
// Odgrywamy ten sam anonimowy zapis dla obu wydań, bez łączenia się z panelem i dostawcami.
import { spawn, execFileSync } from "node:child_process";
import { createHash, X509Certificate } from "node:crypto";
import { once } from "node:events";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createSecureServer } from "node:http2";
import { cpus, loadavg, tmpdir } from "node:os";
import { join } from "node:path";
import { setTimeout as odczekaj } from "node:timers/promises";
import { gzipSync } from "node:zlib";

const [, , dist, zapis, plik, poprzedni] = process.argv;
const json = (p) => JSON.parse(readFileSync(p, "utf8"));
const dane = json(join(zapis, "dane.json")), statyczne = json(join(zapis, "statyczne.json"));
const strona = readFileSync(join(zapis, "jarvo.html"), "utf8");
const skrot = (x) => createHash("sha256").update(x).digest("hex");
const profil = { szerokosc: 390, wysokosc: 844, spowolnienie: 4, mbps: 10, ms: 60, proby: 5 };
const progi = { zimne: 2000, cieple: 1000 };
const wzorzec = poprzedni === "--wzorzec" ? null : json(poprzedni);
const hq = "/api/plugins/jarvo-hq/";
const rozmowa = dane[hq + "app"].rozmowcy.find((r) => r.klucz === "f:jarvo").watek_id;
const licznik = dane[`${hq}rozmowy/${rozmowa}/licznik`].licznik;
const wersja = /app-rdzen-([a-f0-9]{12})\.js/.exec(readFileSync(join(dist, "index.js"), "utf8"))[1];
const lekki = existsSync(join(dist, "start.html"));
const ekrany = {
  start: ["", ".j-start textarea:not(:disabled)"],
  rozmowa: ["#/o/f:jarvo", ".j-watek:has(.j-os [data-pozycja]) textarea:not(:disabled)"],
  os: ["#/os", ".j-ost-l, .j-osf-w[data-zadanie] .j-osf-l"],
  aktualizacje: ["#/aktualizacje", ".j-akt-lista .j-akt-zdanie, .is-brief .j-rap-nawig button"],
  ustawienia: ["#/ustawienia", ".j-sz-nav button[data-sekcja]"],
};

// Jak w powloka.rs. Zostają powłoka i motyw dokumentu, a nie aplikacja Hermesa.
function dokument() {
  if (!lekki) return strona;
  const react = /<link rel="modulepreload"[^>]* href="([^"]*\/assets\/react-vendor-[\w-]+\.js)"/.exec(strona)[1];
  const wstawka = readFileSync(join(dist, "start.html"), "utf8").replaceAll("@@REACT@@", react);
  return strona.replace(/[ \t]*<script type="module"[^>]* src="[^"]*\/assets\/index-[^"]+\.js"[^>]*><\/script>\n?/, "")
    .replace(/[ \t]*<link\s+(?:rel="modulepreload"|rel="stylesheet"|rel="preconnect")[^>]* href="(?:[^"]*\/assets\/|https:\/\/fonts\.)[^"]*"[^>]*>\n?/g, "")
    .replace("</head>", () => wstawka + "</head>");
}
const typy = { js: "application/javascript", css: "text/css", woff2: "font/woff2", mp3: "audio/mpeg" };
const pamiec = new Map(), braki = new Set();
function odpowiedz(url) {
  const typ = typy[url.split(".").pop()];
  if (url === "/jarvo") return [dokument(), "text/html; charset=utf-8"];
  if (statyczne[url]) {
    const { nazwa, typ, cache } = statyczne[url];
    return [readFileSync(join(zapis, nazwa)), typ, cache];
  }
  const m = /^\/(?:dashboard-plugins\/(?:@default\/)?jarvo-hq\/dist\/|api\/plugins\/jarvo-hq\/)([\w./-]+)$/.exec(url);
  if (m && typ && !m[1].includes("..")) {
    const sciezka = join(dist, m[1]);
    if (!existsSync(sciezka)) { braki.add(url); return null; }
    const staly = lekki && m[1].startsWith("zasoby/");
    return [readFileSync(sciezka), typ, staly ? "private, max-age=31536000, immutable" : "no-store"];
  }
  if (dane[url]) return [JSON.stringify(dane[url]), "application/json"];
  // Nazwę modelu znamy z licznika w zapisie. Wybieraka nie otwieramy w pomiarze.
  if (url === hq + "opcje") return [JSON.stringify({ opcje: { model: licznik.model } }), "application/json"];
  return null;
}
function zbuduj(url) {
  const o = odpowiedz(url);
  if (!o) return null;
  const [dane, typ, cache = "no-store"] = o;
  const naglowki = { "content-type": typ, "cache-control": cache };
  let cialo = Buffer.isBuffer(dane) ? dane : Buffer.from(dane);
  if (cialo.length >= 1024 && /javascript|css|json|html/.test(typ)) {
    cialo = gzipSync(cialo, { level: url.includes("/zasoby/") && lekki ? 9 : 6 });
    naglowki["content-encoding"] = "gzip";
  }
  naglowki["content-length"] = cialo.length;
  return { cialo, naglowki };
}
function odtworz(req, res) {
  const url = req.url.split("?")[0];
  res.on("error", () => {});
  if (req.method !== "GET") { req.resume(); res.writeHead(204); return res.end(); }
  if (url === hq + "strumien") {
    res.writeHead(200, { "content-type": "text/event-stream", "cache-control": "no-store" });
    res.write(`event: hello\ndata: ${JSON.stringify({ wersja })}\n\n`);
    return;
  }
  // Subskrypcja po otwarciu pyta o przyrost. W statycznym zapisie po ostatnim wpisie nic nie przybyło.
  if (url === `${hq}rozmowy/${rozmowa}/os` && new URLSearchParams(req.url.split("?")[1]).get("po") === dane[url].po) {
    res.writeHead(200, { "content-type": "application/json", "cache-control": "no-store" });
    return res.end(JSON.stringify({ pozycje: [], po: dane[url].po, przed: null }));
  }
  if (!pamiec.has(url)) pamiec.set(url, zbuduj(url));
  const o = pamiec.get(url);
  if (!o) { res.writeHead(404, { "content-type": "application/json" }); return res.end("{}"); }
  res.writeHead(200, o.naglowki);
  res.end(o.cialo);
}

// Osobny profil Chromium i kanał CDP przez potoki. Certyfikat istnieje tylko w pamięci tego procesu.
function przegladarka(kat, cert) {
  const klucz = new X509Certificate(cert).publicKey.export({ type: "spki", format: "der" });
  const spki = createHash("sha256").update(klucz).digest("base64");
  const p = spawn("chromium", ["--headless=new", "--disable-gpu", "--no-first-run", "--disable-background-networking",
    "--disable-extensions", "--disable-component-update", "--disable-sync", "--remote-debugging-pipe", `--ignore-certificate-errors-spki-list=${spki}`,
    "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1", `--user-data-dir=${kat}`, "--lang=pl-PL", "about:blank"],
  { stdio: ["ignore", "ignore", "ignore", "pipe", "pipe"] });
  const czekaja = new Map();
  let numer = 0, bufor = "", odbior = null;
  const zamknieto = (e) => { for (const { nie } of czekaja.values()) nie(e); czekaja.clear(); };
  p.on("error", zamknieto);
  p.on("exit", (kod) => zamknieto(new Error(`Chromium: ${kod}`)));
  p.stdio[4].setEncoding("utf8").on("data", (d) => {
    const czesci = (bufor + d).split("\0");
    bufor = czesci.pop();
    for (const tekst of czesci) {
      const m = JSON.parse(tekst);
      if (!m.id) { odbior?.(m); continue; }
      const proba = czekaja.get(m.id);
      czekaja.delete(m.id);
      if (m.error) proba.nie(new Error(m.error.message)); else proba.ok(m.result);
    }
  });
  const cdp = (method, params = {}, sessionId) => new Promise((ok, nie) => {
    if (p.exitCode != null) return nie(new Error(`Chromium: ${p.exitCode}`));
    const id = ++numer;
    czekaja.set(id, { ok, nie });
    p.stdio[3].write(JSON.stringify({ id, method, params, sessionId }) + "\0");
  });
  return { cdp, sluchaj: (f) => { odbior = f; }, async zamknij() {
    if (p.exitCode !== null) return;
    const koniec = once(p, "exit");
    await cdp("Browser.close");
    await koniec;
  } };
}

// Czas strony, nie chwila odczytu wyniku przez sterownik. Sam szkielet, przycisk poza ekranem i spinner się nie liczą.
function obserwuj(selektor) {
  let tresc;
  window.wynikStartu = new Promise((ok) => {
    const klatka = () => {
      const glowna = document.querySelector("[data-jarvo-gotowe] .j-glowna");
      if (glowna && glowna.textContent.trim().length > 20) {
        tresc ??= performance.now();
        const el = glowna.querySelector(selektor), r = el?.getBoundingClientRect();
        if (r?.width && r.height && r.bottom > 0 && r.top < innerHeight && !el.closest("[inert]")) {
          ok({ tresc, uzywalnosc: performance.now(), lekki: !!window.__JARVO_START__ });
          return;
        }
      }
      requestAnimationFrame(klatka);
    };
    requestAnimationFrame(klatka);
    setTimeout(() => ok({ blad: document.querySelector(".j-glowna")?.className || "brak widoku" }), 15000);
  });
}
async function wejscie(b, host, ekran, tryb) {
  const [hash, selektor] = ekrany[ekran];
  const { targetId } = await b.cdp("Target.createTarget", { url: "about:blank" });
  const { sessionId } = await b.cdp("Target.attachToTarget", { targetId, flatten: true });
  const cdp = (m, p) => b.cdp(m, p, sessionId), zadania = new Map();
  let poczatek, gotowy;
  const dokument = new Promise((ok) => { gotowy = ok; });
  b.sluchaj(({ sessionId: sesja, method, params: p }) => {
    if (sesja !== sessionId) return;
    if (method === "Page.frameNavigated" && p.frame.url.startsWith(host)) gotowy();
    if (method === "Network.requestWillBeSent" && p.request.url.startsWith(host + "/")) {
      if (p.type === "Document") poczatek ??= p.timestamp;
      zadania.set(p.requestId, { czas: (p.timestamp - poczatek) * 1000, bajty: 0 });
    }
    const z = zadania.get(p.requestId);
    if (!z) return;
    if (method === "Network.requestServedFromCache" || p.response?.fromDiskCache) z.pamiec = true;
    if (method === "Network.loadingFinished") z.bajty = p.encodedDataLength;
  });
  try {
    await cdp("Page.enable");
    await cdp("Network.enable");
    await cdp("Network.setBlockedURLs", { urls: ["https://fonts.*", "http://*"] });
    await cdp("Emulation.setDeviceMetricsOverride", { width: profil.szerokosc, height: profil.wysokosc, deviceScaleFactor: 2, mobile: true });
    await cdp("Emulation.setTouchEmulationEnabled", { enabled: true });
    await cdp("Emulation.setCPUThrottlingRate", { rate: profil.spowolnienie });
    await cdp("Network.emulateNetworkConditions", { offline: false, latency: profil.ms, downloadThroughput: profil.mbps * 1e6 / 8, uploadThroughput: 5e6 / 8 });
    if (tryb === "zimne") {
      await cdp("Network.clearBrowserCache");
      await cdp("Storage.clearDataForOrigin", { origin: host, storageTypes: "all" });
    }
    await cdp("Page.addScriptToEvaluateOnNewDocument", { source: `(${obserwuj})(${JSON.stringify(selektor)})` });
    const nav = await cdp("Page.navigate", { url: `${host}/jarvo${hash}` });
    if (nav.errorText) throw new Error(nav.errorText);
    await dokument;
    const { result } = await cdp("Runtime.evaluate", { expression: "window.wynikStartu", returnByValue: true, awaitPromise: true });
    const w = result.value;
    if (!w?.uzywalnosc || w.lekki !== lekki) throw new Error(`${ekran}: ${w?.blad || "nie uruchomiono właściwej wersji"}`);
    await odczekaj(250);
    const ruch = [...zadania.values()].filter((z) => z.czas <= w.uzywalnosc && !z.pamiec);
    return { tresc: Math.round(w.tresc), uzywalnosc: Math.round(w.uzywalnosc), zadania: ruch.length,
      kB: Math.round(ruch.reduce((n, z) => n + z.bajty, 0) / 1000) };
  } finally {
    b.sluchaj(null);
    await b.cdp("Target.closeTarget", { targetId });
  }
}
function podsumuj(proby) {
  return Object.fromEntries(Object.keys(proby[0]).map((k) => {
    const a = proby.map((x) => x[k]).sort((a, b) => a - b);
    return [k, { min: a[0], mediana: a[a.length >> 1], max: a.at(-1) }];
  }));
}
const wynik = { wersja, poprzednia: wzorzec?.wersja, lekki, profil, zapis: skrot(JSON.stringify([dane, statyczne, strona])), progi, ekrany: {}, bledy: [] };
function procesor() {
  const czasy = cpus().map((p) => p.times);
  return { razem: czasy.reduce((n, c) => n + c.user + c.nice + c.sys + c.idle + c.irq, 0), wolne: czasy.reduce((n, c) => n + c.idle, 0) };
}
async function pomiar() {
  if (wzorzec && (wzorzec.zapis !== wynik.zapis || JSON.stringify(wzorzec.profil) !== JSON.stringify(profil))) throw new Error("Niezgodny profil lub zapis odpowiedzi");
  const pem = execFileSync("openssl", ["req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-subj", "/CN=localhost", "-keyout", "-", "-out", "-"], { stdio: ["ignore", "pipe", "ignore"] });
  const przed = procesor();
  await odczekaj(500);
  const po = procesor();
  wynik.wolnyProcesorProcent = Math.round(100 * (po.wolne - przed.wolne) / (po.razem - przed.razem));
  const s = createSecureServer({ key: pem, cert: pem }, odtworz);
  s.listen(0, "127.0.0.1");
  await once(s, "listening");
  const host = `https://127.0.0.1:${s.address().port}`, kat = mkdtempSync(join(tmpdir(), "jarvo-cdp-")), b = przegladarka(kat, pem);
  try {
    wynik.przegladarka = (await b.cdp("Browser.getVersion")).product;
    wynik.obciazenie = [loadavg()[0]];
    for (const ekran of Object.keys(ekrany)) {
      const w = wynik.ekrany[ekran] = { zimne: [], cieple: [] };
      for (let i = 0; i < profil.proby; i++) {
        for (const tryb of Object.keys(progi)) w[tryb].push(await wejscie(b, host, ekran, tryb));
      }
      for (const [tryb, prog] of Object.entries(progi)) {
        const stat = podsumuj(w[tryb]);
        w[tryb] = { proby: w[tryb], ...stat };
        console.log(ekran, tryb, JSON.stringify(stat));
        for (const pole of ["tresc", "uzywalnosc"]) {
          const ms = stat[pole].mediana;
          const byl = wzorzec?.ekrany[ekran]?.[tryb]?.[pole]?.mediana;
          if (wzorzec && !(byl > 0)) throw new Error(`${ekran} ${tryb}: brak wyniku odniesienia`);
          if (ms > prog || (wzorzec && ms * 10 > byl * 11)) wynik.bledy.push({ ekran, tryb, pole, ms, prog, byl });
        }
      }
      wynik.obciazenie.push(loadavg()[0]);
    }
    if (braki.size) throw new Error(`Brakuje zasobów: ${[...braki].join(", ")}`);
  } finally {
    await b.zamknij();
    s.close();
    rmSync(kat, { recursive: true, force: true, maxRetries: 3 });
  }
}
try { await pomiar(); } catch (e) { wynik.bledy.push({ blad: e.message }); console.error(e); }
wynik.zaliczono = !wynik.bledy.length;
writeFileSync(plik, JSON.stringify(wynik, null, 2) + "\n");
if (!wynik.zaliczono) process.exitCode = 1;
