// Mózg (hq/web/src/63-mozg.js, 63-mozg-neuron.js) z prawdziwym klientem API (10-api.js) i serwerem, który zna ETag: graf bez
// zmian nie wraca drugi raz, lista stoi przed mapą, spis bierze tematy marek. Uruchamia tests/test_mozg_spis.py.
"use strict";
const fs = require("fs");
const path = require("path");
const vm = require("vm");
const assert = require("assert");

const SRC = path.join(__dirname, "..", "..", "hq", "web", "src");
const czytaj = (p) => fs.readFileSync(path.join(SRC, p), "utf8");
const eq = (a, b) => assert.deepStrictEqual(JSON.parse(JSON.stringify(a)), b);
const chwila = () => new Promise((ok) => setTimeout(ok, 0));
const testy = [];
const test = (nazwa, f) => testy.push([nazwa, f]);

// klatki i porcje pracy ruszają dopiero przez `puscKlatke`
function mozgZSerwerem() {
  const serwer = { graf: null, wersja: "", ciala: 0, puste: 0, pytania: [], przytrzymaj: null }, klatki = [];
  const ctx = vm.createContext({ window: { addEventListener() {} }, PLUGIN: "jarvo-hq", URLSearchParams, Blob, console, performance, setTimeout, clearTimeout,
    requestAnimationFrame: (f) => klatki.push(f), location: { hash: "#/mozg" }, history: { state: null, replaceState() {} },
    isPL: () => true, L: (pl) => pl, T: (k) => k, cx: (...x) => x.filter(Boolean).join(" "), Zasoby: { daj() {} },
    Trasa: { sluchaj() {}, zapamietaj() {} }, Strumien: { naZdarzenie() {} }, Pamiec: { wez: (_, d) => d }, IKONY_WIDOKOW: {},
    NaglowekWidoku() {}, Ikona() {}, Spinner() {}, Przycisk() {}, TrescMd() {}, React: { useSyncExternalStore: (_, f) => f() },
    html: (s, ...v) => ({ s, v }), useState: (v) => [typeof v === "function" ? v() : v, () => {}], useMemo: (f) => f(),
    useRef: (v) => ({ current: v }), useEffect() {},
    fetch: async (url, init) => {
      if (!url.endsWith("/graph")) return { ok: true, status: 200, headers: new Map(), json: async () => ({}) };
      const znana = init.headers["If-None-Match"] || "", { graf, wersja, przytrzymaj } = serwer;
      serwer.pytania.push(znana);
      if (przytrzymaj) await przytrzymaj;
      if (znana === wersja) return { ok: false, status: 304, text: async () => { serwer.puste++; return ""; }, json: async () => { throw new Error("304 nie ma ciała"); } };
      serwer.ciala++;
      return { ok: true, status: 200, headers: new Map([["etag", wersja]]), json: async () => structuredClone(graf) };
    } });
  vm.runInContext(["10-api.js", "63-mozg-neuron.js", "63-mozg.js"].map(czytaj).join("\n")
    + "\n;globalThis.M = { mozgPobierz, mozgWidok, mozgUklad, mozgMapa, mozgTematy, neuronKawalki, MOZG_KATEGORIE, MOZG_SKARBIEC, MozgWidok, MozgWejscie };", ctx);
  const puscKlatke = async () => { klatki.splice(0).forEach((f) => f()); await chwila(); await chwila(); };
  const doKonca = async (p) => {
    let koniec = false;
    p.then(() => { koniec = true; }, () => { koniec = true; });
    for (let i = 0; i < 200 && !koniec; i++) await puscKlatke();
    return p;
  };
  const zacznij = () => ctx.M.mozgPobierz(ctx.M.MOZG_SKARBIEC, false);
  return { M: ctx.M, serwer, klatki, puscKlatke, zacznij, doKonca, pobierz: () => doKonca(zacznij()) };
}
const GRAF = { wezly: [{ id: "user/firma", tytul: "Firma", typ: "fakt" }, { id: "projekty/panel", tytul: "Panel", typ: "projekt" }],
  linki: [{ z: "user/firma", do: "projekty/panel" }] };
const zTematem = (tytul) => ({ ...GRAF, wezly: [...GRAF.wezly, { id: "tematy/x", tytul, typ: "temat" }] });
const zawiera = (w, f) => w === f || (Array.isArray(w) ? w.some((x) => zawiera(x, f)) : !!w && Array.isArray(w.v) && zawiera(w.v, f));

test("powrót bez zmian nie pobiera grafu i nie liczy mapy drugi raz, zmiana pobiera nowy", async () => {
  const { M, serwer, pobierz } = mozgZSerwerem();
  Object.assign(serwer, { graf: GRAF, wersja: '"a"' });
  const pierwszy = await pobierz(), widok = M.mozgWidok(pierwszy, false, M.MOZG_SKARBIEC);
  assert.strictEqual(await pobierz(), pierwszy);
  eq([serwer.pytania, serwer.ciala, serwer.puste], [["", '"a"'], 1, 1]);   // pusta odpowiedź doczytana (inaczej ERR_ABORTED)
  assert.strictEqual(M.mozgWidok(pierwszy, false, M.MOZG_SKARBIEC), widok);
  Object.assign(serwer, { graf: zTematem("Mózg"), wersja: '"b"' });
  const drugi = await pobierz();
  eq(drugi.wezly.map((n) => n._t), ["Firma", "Panel", "Mózg"]);
  assert.strictEqual(await pobierz(), drugi);
  eq(serwer.pytania, ["", '"a"', '"a"', '"b"']);
});

test("spóźniona odpowiedź na starsze pytanie nie cofa pamięci karty", async () => {
  const { serwer, pobierz, zacznij, doKonca } = mozgZSerwerem();
  let pusc;
  Object.assign(serwer, { graf: zTematem("Stary"), wersja: '"a"', przytrzymaj: new Promise((ok) => { pusc = ok; }) });
  const stare = zacznij();
  Object.assign(serwer, { graf: zTematem("Nowy"), wersja: '"b"', przytrzymaj: null });
  const nowe = await pobierz();
  pusc();
  await doKonca(stare);
  assert.strictEqual(await pobierz(), nowe);
  assert.strictEqual(serwer.pytania.at(-1), '"b"');
});

test("lista stoi w pierwszej klatce, a układ mapy rusza dopiero po niej", async () => {
  const { M, serwer, klatki, pobierz, puscKlatke } = mozgZSerwerem();
  Object.assign(serwer, { graf: GRAF, wersja: '"a"' });
  const dane = await pobierz(), widok = M.mozgWidok(dane, false, M.MOZG_SKARBIEC);
  assert.ok(zawiera(M.MozgWidok(), M.MozgWejscie), "lista bez czekania na serwer");
  M.neuronKawalki(M.mozgUklad(widok), () => {});
  assert.strictEqual(widok.uklad, null);
  assert.strictEqual(klatki.length, 1);
  for (let i = 0; i < 100 && !widok.uklad; i++) await puscKlatke();
  eq(widok.uklad.kropki.map((k) => k.id).sort(), ["projekty/panel", "user/firma"]);
});

test("przerwana praca w kawałkach nie kończy", async () => {
  const { M, klatki } = mozgZSerwerem();
  let koniec = false;
  M.neuronKawalki([].values(), () => { koniec = true; })();
  klatki.splice(0).forEach((f) => f());
  await new Promise((ok) => setTimeout(ok, 5));
  assert.strictEqual(koniec, false);
});

test("spis: tematy ogólne i marek od ostatnio ruszanego, bez huba i połączonych; temat marki zostaje w swojej części", () => {
  const { M } = mozgZSerwerem();
  const n = (id, o = {}) => ({ id, _t: id.split("/").pop(), typ: "temat", hub: false, zmieniono: "2026-12-20", ...o });
  const wezly = [n("tematy/_hub-tematy", { hub: true, typ: "hub" }), n("tematy/torty", { temat: { ostatni: "2026-12-12 08:00:00", marka: "" } }),
    n("brands/pola/tematy/ceny", { temat: { ostatni: "2026-12-24", marka: "pola" } }), n("tematy/stary", { status: "przestarzala" })];
  eq(M.mozgTematy(wezly).map((x) => x.id), ["brands/pola/tematy/ceny", "tematy/torty"]);
  const mapa = M.mozgMapa(wezly, M.MOZG_KATEGORIE);
  eq([mapa.gdzie.get("brands/pola/tematy/ceny").kat, mapa.gdzie.get("tematy/torty").kat], ["projekty", "tematy"]);
});

(async () => {
  for (const [nazwa, f] of testy) {
    try { await f(); } catch (e) { console.error(`BŁĄD: ${nazwa}\n${e.stack}`); process.exit(1); }
  }
  console.log(`ok ${testy.length}`);
})();
