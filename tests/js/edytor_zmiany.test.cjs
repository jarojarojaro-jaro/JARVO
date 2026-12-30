// Edytor filmów: autozapis i zamykanie, oś po cięciach, karaoke, odsłuch, pamięć karty i pobieranie. Kod bierzemy z plików
// źródłowych po nazwie funkcji i uruchamiamy w node:vm. Uruchamia tests/test_edytor_zmiany.py; wynik „ok <liczba>”.
"use strict";
const fs = require("fs");
const path = require("path");
const vm = require("vm");
const assert = require("assert");

const SRC = path.join(__dirname, "..", "..", "hq", "web", "src");
const zrodlo = (f) => fs.readFileSync(path.join(SRC, f), "utf8");
const eq = (a, b, opis) => assert.deepStrictEqual(JSON.parse(JSON.stringify(a)), b, opis);
const TESTY = [];
const test = (nazwa, f) => TESTY.push([nazwa, f]);

test("Edytor: zamknięcie wysyła zmianę, na którą czeka autozapis, a zapisy idą po kolei", async () => {
  const kod = fs.readFileSync(path.join(SRC, "45-edytor.js"), "utf8");
  const edZapis = vm.runInContext(kod.match(/^function edZapis\(.*?^}/ms)[0] + "\n;edZapis", vm.createContext({ Promise }));
  const proj = { current: "a" }, baza = { current: 1 }, brudny = { current: true }, wyslane = [];
  let pusc;
  const z = edZapis((tresc, mtime) => { wyslane.push([tresc, mtime]); return new Promise((ok) => { pusc = () => ok({ mtime: mtime + 1 }); }); },
    proj, baza, brudny);
  const chwila = () => new Promise((ok) => setTimeout(ok, 0));
  z.teraz();                                             // autozapis w drodze
  await chwila();
  proj.current = "b";                                    // zmiana tuż przed zamknięciem
  const koniec = z.zalegly();
  pusc(); await chwila();
  assert.strictEqual(brudny.current, true, "zmiana w trakcie zapisu jest dalej niezapisana");
  pusc(); await koniec;
  assert.strictEqual(JSON.stringify(wyslane), JSON.stringify([["a", 1], ["b", 2]]));
  assert.strictEqual(brudny.current, false);
  assert.strictEqual(z.zalegly(), null, "bez zmian nic nie wysyła");
});

// Funkcja edytora wzięta ze źródła po nazwie; `wew` = funkcja w środku VideoEditor (wcięcie 2). Reszta to jej otoczenie.
const zEdytora = (nazwy, { wew = [], ctx = {} } = {}) => {
  const kod = ["44-napisy.js", "45-edytor.js"].map((f) => fs.readFileSync(path.join(SRC, f), "utf8")).join("\n");
  const wez = (n) => (kod.match(new RegExp(`^(?:async )?function ${n}\\(.*?^}`, "ms")) || kod.match(new RegExp(`^(?:const|let) ${n} = .*?;(?: *//[^\\n]*)?$`, "ms")) || [""])[0];
  const zeSrodka = wew.map((n) => kod.match(new RegExp(`^  (?:async )?function ${n}\\(.*?^  }`, "ms"))[0]);
  return vm.runInContext([...nazwy.map(wez), ...zeSrodka].join("\n") + `\n;({ ${[...nazwy.filter((n) => wez(n)), ...wew].join(", ")} })`, vm.createContext(ctx));
};
const OS_EDYTORA = ["clipDur", "layoutClips", "remapTimes", "przypiete", "typoNaOsi", "typoPrzesun", "edSlowaOd"];

test("Edytor: druga część podzielonego napisu karaoke podświetla dalej to samo słowo", () => {
  const napis = { id: "t1", start: 10, end: 13, hl: "#f00", text: "raz dwa trzy", words: [[0, 0.8, "raz"], [1, 1.8, "dwa"], [2, 2.8, "trzy"]] };
  let P = { texts: [napis], clips: [] };
  const M2 = zEdytora([...OS_EDYTORA, "karaokeWords", "karaokeIndex"], { wew: ["split"], ctx: {
    p: P, sel: { type: "text", id: "t1" }, selItem: napis, tRef: { current: 11.4 }, ED_MIN: 0.1, edId: (x) => `${x}2`,
    setCutHint() {}, setSel() {}, H: { apply: (f) => { P = f(P); } } } });
  M2.split();
  const [a, b] = P.texts;
  eq([a.start, a.end, b.start, b.end], [10, 11.4, 11.4, 13]);
  assert.strictEqual(M2.karaokeIndex(a, 11.3), 1);
  assert.strictEqual(M2.karaokeIndex(b, 11.4), 1, "po cięciu dalej „dwa”, nie od początku");
  assert.strictEqual(M2.karaokeIndex(b, 12.1), 2);
  eq(napis.words[0], [0, 0.8, "raz"]);
});

// Te same liczby co w propozycji dla edytor.rs remap_times: podgląd i zmiany agenta muszą dać ten sam napis
const KARAOKE_P0 = { clips: [{ id: "a", src: "f.mp4", in: 0, out: 10, speed: 1 }, { id: "b", src: "f.mp4", in: 10, out: 20, speed: 1 }],
  texts: [{ id: "t1", start: 12, end: 14, text: "raz dwa trzy", words: [[0, 0.5, "raz"], [0.8, 1.2, "dwa"], [1.4, 1.9, "trzy"]] }], audio: [], notes: [] };
test("Edytor: po zmianie tempa, przycięciu i przestawieniu klipu karaoke idzie z mową", () => {
  const { remapTimes } = zEdytora(OS_EDYTORA);
  const po = (clips) => { const x = remapTimes(KARAOKE_P0, { ...KARAOKE_P0, clips }).texts[0]; return [x.start, x.end, x.words]; };
  const [a, b] = KARAOKE_P0.clips;
  eq(po([a, { ...b, speed: 2 }]), [11, 12, [[0, 0.25, "raz"], [0.4, 0.6, "dwa"], [0.7, 0.95, "trzy"]]]);
  eq(po([a, { ...b, speed: 0.5 }]), [14, 18, [[0, 1, "raz"], [1.6, 2.4, "dwa"], [2.8, 3.8, "trzy"]]]);
  eq(po([a, { ...b, in: 13 }]), [10, 11, [[0, 0, "raz"], [0, 0.2, "dwa"], [0.4, 0.9, "trzy"]]]);      // źródło 10-13 s wycięte
  eq(po([b, a]), [2, 4, KARAOKE_P0.texts[0].words]);
});

test("Edytor: karaoke pamięta słowa sprzed początku osi po cięciu i po wstawieniu klipu", () => {
  const { remapTimes } = zEdytora(OS_EDYTORA);
  const a = { id: "a", src: "f.mp4", in: 0, out: 10, speed: 1 }, words = [[-1, -0.5, "raz"], [-0.2, 0.4, "dwa"], [0.5, 1, "trzy"]];
  const P0 = { clips: [a], texts: [{ id: "t1", start: 0, end: 2, text: "raz dwa trzy", words }], audio: [], notes: [] };
  const po = (clips) => { const x = remapTimes(P0, { ...P0, clips }).texts[0]; return [x.start, x.words]; };
  eq(po([{ ...a, out: 5 }, { ...a, id: "a2", in: 8 }]), [0, words]);
  eq(po([{ id: "n", src: "g.mp4", in: 0, out: 3, speed: 1 }, a]), [3, words]);
});

test("Edytor: wycięcie pauzy z osi zabiera też kawałek dźwięku przypiętego do obrazu", () => {
  const klip = { id: "a", src: "f.mp4", in: 0, out: 20, speed: 1 };
  let P = { clips: [klip], notes: [{ id: "n", t: 12 }], texts: [{ id: "t1", start: 3, end: 4 }, { id: "t2", start: 10, end: 12, hl: "#f00", text: "raz dwa", words: [[0, 0.5, "raz"], [1, 1.5, "dwa"]] }],
    audio: [{ id: "g", linked: true, start: 0, in: 0, out: 20 }, { id: "m", start: 9, in: 0, out: 4 }],
    typo: { bloki: [{ id: "b", start: 10, end: 12, slowa: [{ t: 1, k: 1.5, tekst: "dwa" }] }] } };
  const cel = { get current() { return P; } };
  const { cutTimeline } = zEdytora(OS_EDYTORA, { wew: ["cutTimeline"], ctx: { projRef: cel, edId: (x) => `${x}9`, H: { apply: (f) => { P = f(P); } } } });
  assert.strictEqual(cutTimeline([[5, 8]]), 3);
  eq(P.clips.map((c) => [c.in, c.out]), [[0, 5], [8, 20]]);
  eq(P.audio.map((m) => [m.id, m.start, m.in, m.out]), [["g", 0, 0, 5], ["g-1", 5, 8, 20], ["m", 6, 0, 4]]);
  eq(P.texts.map((x) => [x.start, x.end]), [[3, 4], [7, 9]]);
  eq(P.texts[1].words, [[0, 0.5, "raz"], [1, 1.5, "dwa"]]);
  eq([P.notes[0].t, P.typo.bloki[0].start, P.typo.bloki[0].end, P.typo.bloki[0].slowa[0].t], [9, 7, 9, 1]);

  // ten sam fragment pliku dwa razy na osi, pauza wycięta w obu: każdy kawałek dźwięku i napis zostaje przy swoim klipie
  P = { clips: [{ ...klip, out: 10 }, { ...klip, id: "b", out: 10 }], notes: [], texts: [{ id: "t", start: 18, end: 19 }],
    audio: [{ id: "g", linked: true, start: 0, in: 0, out: 10 }, { id: "h", linked: true, start: 10, in: 0, out: 10 }] };
  let nr = 0;
  const dwa = zEdytora(OS_EDYTORA, { wew: ["cutTimeline"], ctx: { projRef: cel, edId: (x) => `${x}${++nr}`, H: { apply: (f) => { P = f(P); } } } });
  dwa.cutTimeline([[5, 8], [15, 18]]);
  eq(P.audio.map((m) => [m.id, m.start, m.in, m.out]), [["g", 0, 0, 5], ["g-1", 5, 8, 10], ["h", 7, 0, 5], ["h-1", 12, 8, 10]]);
  eq([P.texts[0].start, P.texts[0].end], [12, 13]);
});

// Te same przypadki liczy edytor.remap_times (tests/test_edytor_zmiany.py): podgląd i zmiany agenta dają ten sam film.
test("Edytor: kilka cięć w jednym klipie zostawia napisy, karaoke, muzykę i uwagi przy swoim miejscu", () => {
  let P = null, nr = 0;
  const cel = { get current() { return P; } };
  const { remapTimes, cutTimeline } = zEdytora(OS_EDYTORA, { wew: ["cutTimeline"], ctx: { projRef: cel, edId: (x) => `${x}${++nr}`, H: { apply: (f) => { P = f(P); } } } });
  const wynik = (x) => [x.texts.map((t) => [t.id, t.start, t.end, ...(t.words ? [t.words] : [])]), x.audio[0].start, x.notes[0].t, [x.typo.bloki[0].start, x.typo.bloki[0].end]];
  for (const c of JSON.parse(fs.readFileSync(path.join(__dirname, "..", "data", "edytor_ciecia.json"), "utf8"))) {
    const P0 = { clips: c.przed, texts: c.napisy.map(([id, start, end, words]) => ({ id, start, end, ...(words ? { words } : {}) })),
      audio: [{ id: "m", start: c.chwila[0], in: 0, out: 4 }], notes: [{ id: "n", t: c.chwila[0] }], typo: { bloki: [{ id: "b", start: c.typo[0][0], end: c.typo[0][1], slowa: [] }] } };
    const jest = [c.napisy_po, c.chwila[1], c.chwila[1], c.typo[1]];
    eq(wynik(remapTimes(P0, { ...P0, clips: c.po })), jest, c.nazwa);
    P = P0;
    cutTimeline(c.ciecia);
    eq(P.clips.map((x) => [x.src, +x.in.toFixed(3), +x.out.toFixed(3)]), c.po.map((x) => [x.src, x.in, x.out]), c.nazwa);
    eq(wynik(P), jest, c.nazwa);
  }
});

test("Edytor: czas tuż przed pełną minutą pokazuje minutę, a nie 60 sekund", () => {
  const { edTC, fmtT } = zEdytora(["edTC", "fmtT"]);
  eq([59.996, 59.99, 60, 125.2, 119.9951, 0, -1].map((s) => edTC(s)), ["01:00.00", "00:59.99", "01:00.00", "02:05.20", "02:00.00", "00:00.00", "00:00.00"]);
  eq([fmtT(59.996, true), fmtT(59.99, true), edTC(59.996, false), fmtT(59.996)], ["1:00.00", "0:59.99", "00:59", "0:59"]);
});

// Autozapis z prawdziwego kodu edytora (otwarcie, wczytanie wersji z dysku, zapis, zamykanie) na małym Reaccie.
const edytorZapisu = () => {
  const kod = fs.readFileSync(path.join(SRC, "45-edytor.js"), "utf8");
  const wez = (re) => kod.match(re)[0];
  const w = { zapisy: [], timery: new Map(), sluchacze: {}, zamkniety: 0, odpowiedz: async () => ({ mtime: 2 }), dysk: { project: { v: "dysk" }, project_mtime: 1 } };
  const haki = [], efekty = [];
  let i = 0, nr = 0, brudny = true;
  const inne = (a, b) => !a || !b || a.some((x, k) => !Object.is(x, b[k]));
  const nasluch = { hidden: false, addEventListener: (n, fn) => { w.sluchacze[n] = fn; }, removeEventListener: (n) => { delete w.sluchacze[n]; } };
  w.dokument = nasluch;
  const useState = (v) => {
    const h = haki[i] = haki[i] || { v }; i++;
    return [h.v, (n) => { const x = typeof n === "function" ? n(h.v) : n; if (!Object.is(x, h.v)) { h.v = x; brudny = true; } }];
  };
  const useMemo = (fn, deps) => { const h = haki[i] = haki[i] || {}; i++; if (inne(h.deps, deps)) { h.deps = deps; h.v = fn(); } return h.v; };
  const useEffect = (fn, deps) => { const h = haki[i] = haki[i] || {}; i++; if (inne(h.deps, deps)) { h.deps = deps; efekty.push(() => { if (h.koniec) h.koniec(); h.koniec = fn(); }); } };
  const ctx = vm.createContext({ Promise, Set, Error, w, useState, useMemo, useEffect, useRef: (v) => useMemo(() => ({ current: v }), []), useCallback: (fn) => fn,
    document: nasluch, window: nasluch, L: (pl) => pl, path: "/f.mp4", player: { stop() {} }, onClose: () => { w.zamkniety++; },
    edId: (typ) => typ + (++nr), Pamiec: { wez: (k) => w[k], daj: (k, v) => { w[k] = v; } },
    setTimeout: (fn, ms) => { w.timery.set(++nr, { fn, ms }); return nr; }, clearTimeout: (id) => w.timery.delete(id),
    api: { editInfo: async () => w.dysk, editStamp: async () => ({ kto: "jarvo-wideo", mtime: 9 }),
      editSave: (_p, tresc, baza, force) => { w.zapisy.push([tresc.v, baza, !!force]); return w.odpowiedz(); } } });
  const Edytor = vm.runInContext(wez(/^function edZapis\(.*?^}/ms) + wez(/^function useHistory\(.*?^}/ms) + `;(function () {
    const [info, setInfo] = useState(null), [conflict, setConflict] = useState(null), [saved, setSaved] = useState("");
    const H = useHistory(null), p = H.p, projRef = useRef(p), baseRef = useRef(0), dirtyRef = useRef(false), zywyRef = useRef(true), speechTried = useRef(null);
    projRef.current = p;
    const prepare = async (d) => d.project, zmStanyOdNowa = () => {}, setToast = () => {}, setErr = (e) => { throw e; };
    ${wez(/^  useEffect\(\(\) => \{\n    let alive = true;\n    if \(!api\.editInfo\).*?^  \}, \[path\]\);/ms)}
    ${wez(/^  async function reloadProject\(.*?^  \}/ms)}
    ${wez(/^  \/\/ autozapis projektu obok filmu$.*?(?=^  const total = )/ms)}
    Object.assign(w, { H, saved, conflict, setConflict, reloadProject, keepMine, brudny: dirtyRef, zamknij: typeof zamknij === "function" ? zamknij : null });
  })`, ctx);
  w.rysuj = async () => {
    for (let n = 0; n < 40; n++) {
      if (brudny) { brudny = false; i = 0; Edytor(); efekty.splice(0).forEach((f) => f()); }
      await new Promise((ok) => setImmediate(ok));
    }
  };
  w.czas = async (ms = 1200) => { for (const [id, t] of [...w.timery]) { if (t.ms === ms) { w.timery.delete(id); t.fn(); } } await w.rysuj(); };
  w.edytuj = async (v) => { w.H.apply(() => ({ v })); await w.rysuj(); };
  w.schowaj = async () => { nasluch.hidden = true; w.sluchacze.visibilitychange(); await w.rysuj(); nasluch.hidden = false; };
  w.odmontuj = () => haki.forEach((h) => h.koniec && h.koniec());
  return w;
};

test("Edytor: podczas odczytu innej wersji nie ginie dopisany w tym czasie tekst", async () => {
  const w = edytorZapisu();
  await w.rysuj();
  let zwolnij;
  w.dysk = new Promise((ok) => { zwolnij = ok; });
  const pobieranie = w.reloadProject("jarvo-wideo");
  await w.edytuj("lokalny napis");
  zwolnij({ project: { v: "obcy napis" }, project_mtime: 5 });
  await pobieranie; await w.rysuj();
  assert.strictEqual(w.H.p.v, "lokalny napis");
  assert.strictEqual(w.conflict.mtime, 5);
  await w.czas();
  assert.deepStrictEqual(w.zapisy, []);
});

test("Edytor: jedna zmiana to jeden zapis, wczytanie i powrót do zapisanej wersji to nie zmiana, a zmiana w trakcie zapisu nie ginie", async () => {
  const w = edytorZapisu();
  const ile = (n, opis) => assert.strictEqual(w.zapisy.length, n, `${opis}: ${JSON.stringify(w.zapisy)}`);
  await w.rysuj();
  await w.schowaj(); await w.czas();
  ile(0, "otwarty i niezmieniony film nie jest zapisywany");
  assert.strictEqual(w.brudny.current, false);

  await w.edytuj("a");
  let pusc;
  w.odpowiedz = () => new Promise((ok) => { pusc = () => ok({ mtime: 2 }); });
  await w.schowaj(); await w.czas();                      // autozapis rusza, gdy zapis schowanej karty jest w drodze
  pusc(); await w.rysuj();
  ile(1, "jedna zmiana to jeden zapis");
  assert.strictEqual(w.saved, "zapisano");
  w.odpowiedz = async () => ({ mtime: 3 });
  await w.edytuj("b"); await w.schowaj(); await w.czas();
  ile(2, "autozapis po zapisie schowanej karty");
  assert.strictEqual(w.saved, "zapisano");

  w.dysk = { project: { v: "wideograf" }, project_mtime: 5 };
  await w.reloadProject("jarvo-wideo"); await w.rysuj();
  assert.strictEqual(w.brudny.current, false, "wczytana wersja Wideografa to nie zmiana właściciela");
  await w.czas(); await w.schowaj();
  ile(2, "wczytanie wersji Wideografa");
  w.H.undo(); await w.rysuj(); await w.czas();
  assert.deepStrictEqual(w.zapisy[2], ["b", 5, false], "cofnięcie wczytania to zmiana");

  await w.edytuj("moja");
  w.setConflict({ kto: "jarvo-wideo" }); await w.rysuj();
  await w.keepMine(); await w.rysuj(); await w.czas();
  ile(4, "„Zostaw moją” zapisuje raz");
  assert.strictEqual(w.zapisy[3][2], true);
  assert.strictEqual(w.saved, "zapisano");

  await w.edytuj("c"); w.H.undo(); await w.rysuj(); await w.czas();
  ile(4, "powrót do zapisanej wersji");
  await w.edytuj("d");
  w.odpowiedz = () => new Promise((ok) => { pusc = () => ok({ mtime: 7 }); });
  await w.czas(); w.H.undo(); await w.rysuj(); pusc(); await w.rysuj();
  await w.czas(); pusc(); await w.rysuj();
  assert.deepStrictEqual(w.zapisy.slice(4).map((z) => z[0]), ["d", "moja"], "cofnięcie w trakcie zapisu też trafia na dysk");
});

test("Edytor: zamykana karta pyta o niezapisaną zmianę, a „Zamknij” czeka na zapis", async () => {
  const w = edytorZapisu();
  await w.rysuj();
  const wyjscie = () => { let pyta = false; w.sluchacze.beforeunload({ preventDefault() { pyta = true; } }); return pyta; };
  assert.strictEqual(wyjscie(), false, "bez zmian karta zamyka się od razu");
  await w.edytuj("a");
  assert.strictEqual(wyjscie(), true, "niezapisana zmiana: przeglądarka pyta przed zamknięciem karty");
  w.odpowiedz = async () => { throw new Error("HTTP 500"); };
  await w.zamknij(); await w.rysuj();
  assert.strictEqual(w.zamkniety, 0, "nieudany zapis zostawia edytor otwarty");
  assert.match(w.saved, /jeszcze raz/);
  await w.zamknij();
  assert.strictEqual(w.zamkniety, 1, "drugie kliknięcie zamyka");
  const w2 = edytorZapisu();
  await w2.rysuj(); await w2.edytuj("b"); await w2.zamknij();
  assert.deepStrictEqual([w2.zapisy.length, w2.zamkniety], [1, 1], "udany zapis i zamknięcie jednym kliknięciem");

});

test("Edytor: nieudany zapis próbuje sam jeszcze raz, a odrzucony projekt nie", async () => {
  const w = edytorZapisu();
  await w.rysuj(); await w.edytuj("a");
  w.odpowiedz = async () => { throw Object.assign(new Error("baza zajęta"), { status: 503 }); };
  await w.czas();
  assert.match(w.saved, /^nie zapisano: baza zajęta/);
  assert.strictEqual(w.brudny.current, true);
  w.odpowiedz = async () => ({ mtime: 3 });
  await w.czas(5000);
  eq([w.zapisy.map((z) => z[0]), w.saved, w.brudny.current], [["a", "a"], "zapisano", false]);
  await w.edytuj("b");
  w.odpowiedz = async () => { throw Object.assign(new Error("za duży"), { status: 400 }); };
  await w.czas(); await w.czas(5000);
  assert.strictEqual(w.zapisy.length, 3, "tego samego projektu nie ma po co wysyłać drugi raz");
  await w.edytuj("c");
  w.odpowiedz = async () => { throw Object.assign(new Error("zmienił się"), { status: 409, conflict: true }); };
  await w.czas(); await w.czas(5000);
  assert.strictEqual(w.zapisy.length, 4);
  assert.strictEqual(w.conflict.kto, "jarvo-wideo", "przy zmianie agenta wybiera właściciel");
});

// klient API z prawdziwych plików; `odpowiedz(url, init)` daje [status, treść]
const klientApi = (odpowiedz, { pl = true, navigator = {}, widoczna = "visible" } = {}) => {
  const slad = { zadania: [], klikniete: [], location: { origin: "http://100.64.0.1:9119", href: "" } };
  const ctx = vm.createContext({ PLUGIN: "jarvo-hq", React: {}, SLOWNIK: null, navigator, URL, URLSearchParams, Blob, TypeError, console, Map, Set, encodeURIComponent,
    setTimeout: (f) => setImmediate(f), clearTimeout() {}, location: slad.location, isPL: () => pl, L: (a, b) => (pl ? a : b), T: (k) => (pl ? "" : "en:") + k,
    window: { __HERMES_SESSION_TOKEN__: "klucz", addEventListener() {} },
    document: { visibilityState: widoczna, body: { appendChild() {} }, createElement: () => ({ click() { slad.klikniete.push(this.href); }, remove() {} }) },
    fetch: async (url, i) => {
      slad.zadania.push({ url: String(url), ...i });
      const o = odpowiedz(String(url), i);
      if (!o) throw new TypeError("Failed to fetch");
      return new Response(JSON.stringify(o[1]), { status: o[0], headers: { "content-type": "application/json" } });
    } });
  vm.runInContext(zrodlo("10-api.js") + zrodlo("43-api-edytora.js") + "\n;globalThis.M = { api, downloadFile, otworzPlik, edBlad };", ctx);
  return Object.assign(slad, ctx.M);
};

test("Edytor: zapis kończy się po zamknięciu karty, a błąd ma jeden język i kod", async () => {
  const w = klientApi(() => [200, { ok: true }]);
  await w.api.editSave("/f.mp4", { t: "ą".repeat(100) }, 1);
  await w.api.editSave("/f.mp4", { t: "ą".repeat(33000) }, 1);
  eq(w.zadania.map((z) => z.keepalive), [true, false], "keepalive ma limit 64 KB");
  eq(JSON.parse(w.zadania[0].body).force, false);
  const blad = async (pl, odp) => klientApi(() => odp, { pl }).api.editSave("/f.mp4", {}, 1).then(() => null, (e) => [e.status, e.message, e.conflict]);
  const zdanie = [503, { detail: "Nic nie zapisuję. / Nothing was saved." }];
  eq(await blad(true, zdanie), [503, "Nic nie zapisuję.", false]);
  eq(await blad(false, zdanie), [503, "Nothing was saved.", false]);
  eq((await blad(false, [409, { detail: "Zmieniony / Changed" }])).slice(1), ["Changed", true]);
  eq((await blad(false, null))[1], "en:blad.siec");
  assert.strictEqual(w.edBlad("a / b / c"), "a / b / c", "tekst spoza wzoru zostaje cały");
});

test("Pobierz: plik bierze przeglądarka z biletem, oryginał na życzenie, a z ikony na iPhonie Safari", async () => {
  const bilet = () => [200, { bilet: "b1" }], adres = "http://100.64.0.1:9119/api/plugins/jarvo-hq/file?bilet=b1&download=1", film = { path: "/x/film.mp4", name: "film.mp4" };
  const zwykla = klientApi(bilet, { navigator: { maxTouchPoints: 5 } });
  assert.strictEqual(await zwykla.downloadFile(film), "plik.pobieram");
  await zwykla.downloadFile(film, true);
  eq(zwykla.klikniete, [adres, adres]);
  eq(zwykla.zadania.map((z) => [z.method, z.url, JSON.parse(z.body).oryginal]), [["POST", "/api/plugins/jarvo-hq/file/bilet", false], ["POST", "/api/plugins/jarvo-hq/file/bilet", true]]);
  const ikona = { standalone: true, maxTouchPoints: 5 }, wSafari = klientApi(bilet, { navigator: ikona, widoczna: "hidden" });
  assert.strictEqual(await wSafari.downloadFile(film), "plik.w_safari");
  eq([wSafari.location.href, wSafari.klikniete], [`x-safari-${adres}`, []]);
  await assert.rejects(klientApi(bilet, { navigator: ikona }).otworzPlik("/x/film.mp4"), /plik\.bez_safari/);
  await assert.rejects(klientApi(() => [404, { blad: { komunikat: "x" } }]).downloadFile(film), /plik\.media_brak/);
  await assert.rejects(klientApi(() => null, { pl: false }).downloadFile(film), /en:blad\.siec/);
});

// Odsłuch „Czysty głos” (R6-08): zamknięcie edytora w czasie grania i w czasie czekania na próbkę
test("Edytor: odsłuch „Czysty głos” milknie z edytorem, a drugie kliknięcie przed próbką go anuluje", async () => {
  const kod = fs.readFileSync(path.join(SRC, "45-edytor.js"), "utf8");
  const poczatek = kod.match(/^  const zywyRef = .*?^(?=  const \[meta, setMeta\])/ms)[0], odsluch = kod.match(/^  async function glosOdsluch\(.*?^  }/ms)[0];
  const edytor = (probka) => {
    const s = { graja: 0, zwolnione: [], sprzatanie: [], alerty: [], utworzone: 0 };
    const ctx = vm.createContext({ useRef: (v) => ({ current: v }), useEffect: (f) => { s.sprzatanie.push(f()); }, setGlosBusy(v) { s.busy = v; }, alert: (t) => s.alerty.push(t), segs: [], t: 0, audioDur: () => 1,
      api: { editGlosProbka: () => probka }, URL: { createObjectURL: () => `blob:${++s.utworzone}`, revokeObjectURL: (u) => s.zwolnione.push(u) },
      Audio: class { constructor(src) { this.src = src; } async play() { s.graja++; } pause() { s.graja--; } } });
    s.odsluch = vm.runInContext(`${poczatek}\n${odsluch}\n;glosOdsluch`, ctx);
    s.zamknij = () => s.sprzatanie.forEach((f) => f && f());
    return s;
  };
  const x = { src: "g.wav", in: 0, out: 5, start: 0, voice: "lekko" };
  const e1 = edytor(Promise.resolve("p"));
  await e1.odsluch("audio", x);
  assert.strictEqual(e1.graja, 1);
  e1.zamknij();
  assert.deepStrictEqual([e1.graja, e1.zwolnione], [0, ["blob:1"]], "zamknięty edytor milknie i oddaje pamięć");
  let gotowa;
  const e2 = edytor(new Promise((ok) => { gotowa = ok; }));
  const czeka = e2.odsluch("audio", x);
  e2.zamknij();
  gotowa("p");
  await czeka;
  assert.deepStrictEqual([e2.graja, e2.utworzone, e2.alerty], [0, 0, []], "próbka gotowa po zamknięciu nie gra");
  const e3 = edytor(Promise.resolve("p"));
  await e3.odsluch("audio", x);
  await e3.odsluch("audio", x);
  assert.deepStrictEqual([e3.graja, e3.zwolnione, e3.alerty], [0, ["blob:1"], []], "drugie kliknięcie zatrzymuje");
  let gotowe;
  const e4 = edytor(new Promise((ok) => { gotowe = ok; }));
  const klikniecia = [e4.odsluch("audio", x), e4.odsluch("audio", x)];
  assert.strictEqual(e4.busy, "", "drugie kliknięcie w czasie pobierania anuluje odsłuch");
  klikniecia.push(e4.odsluch("audio", x));
  gotowe("p");
  await Promise.all(klikniecia);
  assert.deepStrictEqual([e4.graja, e4.utworzone, e4.busy, e4.alerty], [1, 1, "gra", []], "gra tylko ostatnio zamówiona próbka");
  await e4.odsluch("audio", x);
  assert.deepStrictEqual([e4.graja, e4.zwolnione, e4.busy], [0, ["blob:1"], ""]);
});

test("Edytor: po zamknięciu nic nie zostaje w pamięci karty, a zamówione wcześniej miniatury już nie powstają", async () => {
  const zywe = new Set(), pobrane = [];
  let nr = 0;
  const plotno = { getContext: () => ({ drawImage() {}, fillRect() {} }), toBlob: (ok) => ok({}) };
  const film = { addEventListener: (_, f) => setImmediate(f), removeEventListener() {}, removeAttribute() {}, load() {} };
  const audioUrls = new Map(), kolorObrazy = new Map();
  const E = zEdytora(["edOtwarcie", "edUrls", "edProxyNeed", "edPodglad", "edZwolnij", "mediaUrl", "releaseMedia", "clamp", "THUMB_H", "filmstrip", "WAVE_H", "waveH", "decodeSmall", "waveform"], { ctx: {
    audioUrls, kolorObrazy, thumbQueue: Promise.resolve(), setTimeout: (f) => setImmediate(f), api: { fileBlob: async (p) => { pobrane.push(p); return {}; } }, fetch: async () => ({ arrayBuffer: async () => new ArrayBuffer(8) }),
    window: { OfflineAudioContext: class { async decodeAudioData() { return { duration: 1, length: 60, numberOfChannels: 1, getChannelData: () => new Float32Array(60) }; } } },
    document: { createElement: (co) => ({ ...(co === "canvas" ? plotno : film) }) },
    URL: { createObjectURL: () => { zywe.add(`blob:${++nr}`); return `blob:${nr}`; }, revokeObjectURL: (u) => zywe.delete(u) } } });
  const chwila = async () => { for (let i = 0; i < 5; i++) await new Promise((ok) => setImmediate(ok)); };
  const m = await E.filmstrip("a.mp4", { duration: 9, w: 16, h: 9 }), f = await E.waveform("m.mp3", { duration: 1 });
  assert.ok(zywe.has(m.url) && zywe.has(f.url));
  zywe.add("blob:odsluch"); audioUrls.set("m", "blob:odsluch");
  zywe.add("blob:klatka"); kolorObrazy.set("k", Promise.resolve("blob:klatka"));
  const wKolejce = [E.filmstrip("b.mp4", { duration: 9, w: 16, h: 9 }), E.waveform("n.mp3", { duration: 1 })];
  await Promise.resolve();
  E.edZwolnij();
  const wyniki = await Promise.all(wKolejce);
  await chwila();
  eq([...zywe], [], "adresy blob");
  assert.ok(wyniki.every((x) => !x || !x.url));
  assert.ok(!pobrane.includes("n.mp3"), "fala z kolejki nie pobiera pliku po zamknięciu");
  assert.ok((await E.filmstrip("a.mp4", { duration: 9, w: 16, h: 9 })).url, "następne otwarcie działa");
});

test("Menu Audio: kliknięcie w czasie pobierania anuluje odsłuch, a zamknięte menu milczy", async () => {
  const s = { gra: null, graja: 0, sprzatanie: null };
  const useOdsluch = vm.runInNewContext(zrodlo("44-audio.js").match(/^function useOdsluch\(.*?^}/ms)[0] + "\n;useOdsluch", {
    audioUrls: new Map(), useRef: (() => { const r = []; let i = 0; s.odNowa = () => { i = 0; }; return (v) => (r[i++] = r[i - 1] || { current: v }); })(),
    useState: () => [s.gra, (v) => { s.gra = typeof v === "function" ? v(s.gra) : v; }], useEffect: (f) => { s.sprzatanie = s.sprzatanie || f(); },
    URL: { createObjectURL: () => "blob:1" }, Audio: class { async play() { s.graja++; } pause() { s.graja--; } } });
  const rysuj = () => { s.odNowa(); return useOdsluch(); };
  const pobieranie = () => { let gotowe; const p = new Promise((ok) => { gotowe = ok; }); return [() => p, gotowe]; };
  const [p1, daj1] = pobieranie();
  const k1 = rysuj().graj("a", p1), k2 = rysuj().graj("a", p1);
  daj1({}); await Promise.all([k1, k2]);
  eq([s.graja, s.gra], [0, null], "drugie kliknięcie anuluje");
  const [p2, daj2] = pobieranie(), [p3, daj3] = pobieranie();
  const k3 = rysuj().graj("b", p2), k4 = rysuj().graj("c", p3);
  daj2({}); daj3({}); await Promise.all([k3, k4]);
  eq([s.graja, s.gra], [1, "c"], "gra tylko ostatnio kliknięty");
  rysuj().stop();
  const [p4, daj4] = pobieranie(), k5 = rysuj().graj("d", p4);
  s.sprzatanie();
  daj4({}); await k5;
  assert.strictEqual(s.graja, 0, "menu zamknięte przed końcem pobierania");
});

(async () => {
  for (const [nazwa, f] of TESTY) {
    try { await f(); } catch (e) { console.error(`BŁĄD: ${nazwa}\n${e.stack}`); process.exit(1); }
  }
  console.log(`ok ${TESTY.length}`);
})();
