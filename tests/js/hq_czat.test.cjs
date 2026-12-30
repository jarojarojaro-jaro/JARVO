// Rozmowa i panel (hq/web/src): okno osi i zapas historii, powroty i rozmowa na zapas, zatrzymane i urwane tury,
// zespół Jarva i „Wróć do zadań”, cytaty wklejek, lista rozmówców, podglądy i szczegóły kroku. Prawdziwe źródła w
// node:vm, bez przeglądarki. Uruchomienie: `node tests/js/hq_czat.test.cjs` (pytest: tests/test_panel_czat.py).
"use strict";
process.env.TZ = "Europe/Warsaw";
const fs = require("node:fs"), path = require("node:path"), vm = require("node:vm"), assert = require("node:assert");

const SRC = path.join(__dirname, "..", "..", "hq", "web", "src");
const PLIKI = ["02-sklep.js", "03-trasa.js", "04-i18n.js", "05-skroty.js", "06-tokeny.js", "07-sciezki.js", "12-wzmianki.js",
  "13-markdown.js", "14-czas.js", "15-os.js", "17-aplikacje-pamiec.js", "33-komendy.js", "33-stopka.js", "37-podagenci.js", "64-raporty.js"];
const PRZED = `const React = { useSyncExternalStore: (_, f) => f(), useDeferredValue: (v) => v }; const useMemo = (f) => f(); const useRef = (v) => ({ current: v }); const EFEKTY = [], useEffect = (f, od) => { EFEKTY.push(Object.assign(f, { od })); };
let HQ_LANG = null; const isPL = () => T.wymus !== "en"; const Zasoby = { daj() {}, naZapas() {}, wczytaj: async () => {} };
const nazwaRozmowcy = (r) => (!isPL() && r.nazwa_en) || r.nazwa; const nazwaAgenta = (a) => a || "";\n`;
const kod = PRZED + PLIKI.map((f) => fs.readFileSync(path.join(SRC, f), "utf8")).join("\n")
  + "\n;({ rozmowcaZTrasy, klawiaturaWysunieta, T, SLOWNIK, Czas, Trasa, Os, Md, Pisanie, Wzmianki, Komendy, utworzSklep, stanPoczatkowy, plytko, sklep, bezZnakowMd, kluczDnia })";
const kontekst = vm.createContext({ Intl, Date, Math, JSON, URLSearchParams, setTimeout, clearTimeout, console, Set, Map,
  encodeURIComponent, decodeURIComponent, Number, String, Object, Array, RegExp });
const M = vm.runInContext(kod, kontekst, { filename: "hq-czat.js" });
const { T, SLOWNIK, Czas, Trasa, Os, Md, Pisanie, Wzmianki, Komendy, utworzSklep, stanPoczatkowy, plytko, bezZnakowMd, kluczDnia } = M;
// ta sama funkcja, którą panel liczy, do kiedy oś jest kompletna
const AKTYWNOSC = /const aktywnoscWatku = [\s\S]*?;\n/.exec(fs.readFileSync(path.join(SRC, "16-akcje.js"), "utf8"))[0];
const zrodloStartu = (p) => fs.readFileSync(path.join(SRC, p), "utf8");

let ile = 0;
const ASYNC_AKT = [], ASYNC = [];
const BLEDY = [];
const blad = (nazwa, e) => { BLEDY.push(nazwa); console.error(`BŁĄD: ${nazwa}\n${e.stack || e}`); process.exitCode = 1; };
function test(nazwa, f) {
  try { f(); ile++; } catch (e) { blad(nazwa, e); }
}
const eq = (a, b) => assert.deepStrictEqual(JSON.parse(JSON.stringify(a)), b);

test("stała rozmowa otwarta adresem wątku albo aplikacji idzie na ekran rozmówcy, zwykły wątek i aplikacja ze stroną zostają", () => {
  const roz = [{ klucz: "s:op", cel: "op", watek_id: "w_1" }, { klucz: "f:jarvo-workout", cel: "jarvo-workout", watek_id: "w_2" }];
  const cel = (trasa, apl = []) => M.rozmowcaZTrasy(trasa, roz, apl);
  assert.strictEqual(cel({ widok: "watek", watek: "w_1" }), "s:op");
  assert.strictEqual(cel({ widok: "watek", watek: "w_9" }), null);
  assert.strictEqual(cel({ widok: "app", agent: "jarvo-workout" }, [{ agent: "jarvo-workout", strona: false }]), "f:jarvo-workout");
  assert.strictEqual(cel({ widok: "app", agent: "jarvo-workout" }, [{ agent: "jarvo-workout", strona: true }]), null);
  assert.strictEqual(cel({ widok: "rozmowca", rozmowca: "s:op" }), null);
});

test("klawiatura telefonu: sam fokus w polu to za mało, liczy się niższy widoczny obszar", () => {
  const k = (x) => M.klawiaturaWysunieta({ dotyk: true, fokus: true, wys: 797, maks: 797, okno: 797, ...x });
  assert.strictEqual(k({}), false);                                   // fokus po powrocie do aplikacji, bez klawiatury
  assert.strictEqual(k({ wys: 461 }), true);                          // iPhone: innerHeight bez zmian
  assert.strictEqual(k({ wys: 461, okno: 461 }), true);               // Android: innerHeight maleje razem z widokiem
  assert.strictEqual(k({ wys: 742, okno: 742 }), false);              // sam pasek nad klawiaturą sprzętową
  assert.strictEqual(k({ dotyk: false, wys: 461, okno: 461 }), false);   // niższe okno na komputerze
});

const w = (id, o = {}) => ({ id, tytul: id, aktywnosc_at: 100, przypiety: false, archiwum: false, usuniety_at: null, ...o });
const lista0 = () => stanPoczatkowy().lista;

// ------------------------------------------------------------------------------------------------ strony osi
const p = (id, o = {}) => ({ id, rodzaj: "agent", ts: 1, tekst: id, ...o });
// Render kolejnych stanów tej samej osi z zachowaniem refów, jak po powrocie do Activity.
function oknoWatku(rozmowca, bezWolnychKlatek = false) {
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  let nr, efekty, wezly, sprzatanie;
  const pamiec = [], ref = (v) => pamiec[nr++] ??= { current: v };
  const uklady = [];
  const uklad = (f, od) => {
    const n = efekty.length;
    efekty.push(() => {
      const stary = uklady[n];
      if (stary && od && od.every((x, i) => Object.is(x, stary.od[i]))) return stary.sprzataj;
      stary?.sprzataj?.();
      const sprzataj = f();
      uklady[n] = { od, sprzataj };
      return sprzataj;
    });
  };
  const os = { pozycje: Array.from({ length: 40 }, (_, i) => p(`m${i}`, { przebieg_id: `p${i}` })), przed: "k", akt: 0 };
  const watek = { nieprzeczytane: 0 }, trasa = { rozmowca };
  const stan = { os: { w: os }, watki: { w: watek }, lista: { wg_klucza: {} }, rozmowcy: [], przebiegi: {}, wysylane: {}, ustawienia: {} };
  const el = { scrollHeight: 2400, clientHeight: 600, scrollTop: 0, scrollTo() { this.scrollTop = 1800; },
    querySelector: (s) => { const id = /data-zespol="(.+?)"/.exec(s)?.[1]; return narysowane.includes(id) ? dymek(id) : null; },
    getBoundingClientRect: () => ({ top: 0, bottom: 600 }) };
  // układ: narysowane dymki jeden pod drugim, każdy po 60 px albo tyle, ile ma w `wysokosci`
  const wysokosci = {}, dymki = {};
  let narysowane = [], obserwuj, urosla, pilnujGory, teraz = 0;
  const obserwatorzy = new Set(), kolejka = new Map(), okno = new EventTarget();
  const wskaznik = (typ, pointerId = 1, dane = {}) => okno.dispatchEvent(Object.assign(new Event(typ), { pointerId, ...dane }));
  const pozniej = (f, ms = 0) => { kolejka.set(f, teraz + ms); return f; };
  const odwolaj = (f) => kolejka.delete(f);
  const bezczynnie = (f, opcje) => pozniej(f, bezWolnychKlatek ? opcje?.timeout ?? Infinity : 0);
  const minelo = (ms) => {
    teraz += ms;
    for (const [f, kiedy] of kolejka) if (kiedy <= teraz) { odwolaj(f); f(); }
  };
  const miejsce = (id) => narysowane.slice(0, narysowane.indexOf(id)).reduce((s, x) => s + (wysokosci[x] ?? 60), 0) - el.scrollTop;
  const dymek = (id) => dymki[id] ??= { classList: { contains: () => false }, get isConnected() { return narysowane.includes(id); },
    getBoundingClientRect: () => ({ top: miejsce(id), bottom: miejsce(id) + (wysokosci[id] ?? 60) }) };
  const tresc = { get children() { return narysowane.map(dymek); } };
  let pobrania = 0;
  const ctx = vm.createContext({ Os, T, isPL: () => true, useSklep: (f) => f(stan), plytko, useMemo: (f) => f(), Trasa: { biezaca: () => trasa },
    BanerRozmowcy: 0, PasekPodagentow: 0, useRef: ref, useCallback: (f) => f, useKartyWatku() {}, czekaNaTak: () => false,
    useEffect(f) { if (String(f).includes("new ResizeObserver")) obserwuj = f; if (String(f).includes("new IntersectionObserver")) pilnujGory = f; },
    performance: { now: () => teraz }, setTimeout: pozniej, clearTimeout: odwolaj,
    Zasoby: { oszczednie: () => !!stan.oszczednie },
    IntersectionObserver: class { constructor(f) { this.f = f; } observe() { obserwatorzy.add(this); } disconnect() { obserwatorzy.delete(this); } },
    ResizeObserver: class { constructor(f) { urosla = f; } observe() {} },
    useState(v) { const r = ref(v); return [r.current, (x) => { r.current = typeof x === "function" ? x(r.current) : x; }]; },
    CSS: { escape: (x) => x },
    React: { Fragment: "F", useLayoutEffect: uklad },
    Ruch: { zachowanie: () => "smooth" },
    AbortController, document: okno, sklep: { stan: () => stan },
    window: Object.assign(okno, { IntersectionObserver: true, ResizeObserver: true, requestIdleCallback: bezczynnie, cancelIdleCallback: odwolaj }),
    html: htm.bind((typ, props) => { const w = { typ, ...props }; wezly.push(w); return w; }), cx: (x) => x,
    akcje: { wczesniejsze() { pobrania++; } }, Spinner: 0, Ikona: 0, Kompozytor: 0, Leniwy: "L", ElementOsi: "E" });
  const Watek = vm.runInContext(AKTYWNOSC + zrodloStartu("31-watek.js") + "\n;Watek", ctx);
  const klasa = (c) => wezly.find((w) => w.class === c);
  const rysuj = (ukryta) => {
    nr = 0; efekty = []; wezly = [];
    Watek({ id: "w", rozmowca });
    if (ukryta) return wezly;                                       // schowana w Activity: render bez efektów
    klasa("j-watek-s").ref.current = el;
    klasa("j-os").ref.current = tresc;
    klasa("j-os-gora").ref.current = {};
    narysowane = wezly.map((w) => (w.x || w.grupa)?.id).filter(Boolean);
    sprzatanie = efekty.map((f) => f()).filter(Boolean);
    return wezly;
  };
  const przewin = (t) => { el.scrollTop = t; klasa("j-watek-s").onScroll({ currentTarget: el }); };
  const rosnie = (id, px) => { wysokosci[id] = px; obserwuj(); urosla(); };
  const przeciecie = (...stany) => {
    for (const io of obserwatorzy) io.f(stany.map((isIntersecting) => ({ isIntersecting })));
  };
  const zapas = () => {
    const sprzataj = pilnujGory();
    przeciecie(el.scrollTop < 10 * el.clientHeight);
    return sprzataj;
  };
  const gora = (ms = 500) => {
    const sprzataj = zapas();
    minelo(ms);
    sprzataj?.();
  };
  const schowaj = () => { sprzatanie.forEach((f) => f()); uklady.length = 0; };
  return { os, watek, trasa, stan, okno: ctx.window, el, klasa, wezly: () => wezly, pasek: () => wezly.find((w) => w.nazwa === "PowrotDoZadan"), rysuj, miejsce, przewin, rosnie, gora, zapas, przeciecie, minelo, wskaznik, wysokosci, narysowane: () => narysowane, pobrania: () => pobrania, schowaj };
}

test("Oś po powrocie w trakcie doczytywania zachowuje separator nad pierwszą nieprzeczytaną odpowiedzią", () => {
  const o = oknoWatku();
  o.os.laduje = true;
  o.watek.nieprzeczytane = 21;
  o.rysuj();
  o.os.laduje = false;
  const w = o.rysuj();
  const i = w.findIndex((x) => x.class === "j-nowe");
  assert.ok(i >= 0);
  assert.strictEqual(w[i + 1].x.id, "m19");
});

test("Powrót do rozmowy z pamięci: „Nowe od tąd” czeka na nową wiadomość i nie staje nad przeczytaną", () => {
  const nad = (w) => { const i = w.findIndex((x) => x.class === "j-nowe"); return i < 0 ? null : w[i + 1].x.id; };
  for (const ukryta of [false, true]) {
    const o = oknoWatku();
    o.rysuj();
    o.schowaj();
    if (ukryta) o.rysuj(true);
    Object.assign(o.watek, { nieprzeczytane: 1, aktywnosc_at: 5 });   // lista już wie, oś jeszcze nie
    o.rysuj();
    const w = o.rysuj();
    assert.strictEqual(nad(w), null);
    assert.ok(w.some((x) => x.x?.id === "m39"));
    assert.strictEqual(o.el.scrollTop, 1800);
    o.os.pozycje.push(p("m40"));
    o.os.akt = 5;
    o.watek.nieprzeczytane = 0;                                     // otwarta rozmowa zdążyła się oznaczyć jako przeczytana
    assert.strictEqual(nad(o.rysuj()), "m40");
  }
  // wiadomość była w osi przed wejściem: granica od pierwszej klatki
  const o = oknoWatku();
  o.rysuj();
  o.schowaj();
  o.watek.nieprzeczytane = 1;
  assert.strictEqual(nad(o.rysuj()), "m39");
});

test("Rozmowa złożona na zapas liczy „Nowe od tąd” przy odsłonięciu, nie przy składaniu", () => {
  const nad = (w) => { const i = w.findIndex((x) => x.class === "j-nowe"); return i < 0 ? null : w[i + 1].x.id; };
  const o = oknoWatku("f:jarvo");
  o.trasa.rozmowca = null;                                          // właściciel jest jeszcze na ekranie startu
  o.rysuj(true);
  o.os.pozycje.push(p("m40"));
  Object.assign(o.watek, { nieprzeczytane: 1, aktywnosc_at: 5 });
  o.os.akt = 5;
  o.rysuj(true);
  o.trasa.rozmowca = "f:jarvo";
  o.rysuj();
  assert.strictEqual(nad(o.rysuj()), "m40");
});

test("Schowanie klawiatury na dole nie uruchamia pilnego dokładania", () => {
  const o = oknoWatku();
  o.rysuj();
  const pierwsza = o.narysowane()[0];
  o.el.clientHeight += 300;
  o.przewin(o.el.scrollHeight - o.el.clientHeight);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], pierwsza);
  assert.ok(!o.klasa("j-dodolu"));
});

test("Krótkie pierwsze okno czeka w spoczynku, pilnie rośnie dopiero w ruchu w górę", () => {
  const o = oknoWatku();
  o.el.scrollHeight = 800;
  o.el.scrollTo = () => { o.el.scrollTop = o.el.scrollHeight - o.el.clientHeight; };
  o.rysuj();
  o.gora();
  o.el.scrollHeight += 4 * 60;
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m28");  // 8 na start i 4 w ciszy
  o.el.scrollHeight += 100;                    // dopisana odpowiedź, ruch w dół
  o.przewin(450);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m28");
  o.przewin(300);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m4");
});

test("Strona kończąca się w środku tury nie zwija okna po wchłonięciu pierwszych kroków", () => {
  const o = oknoWatku();
  const kroki = (id) => ({ id, rodzaj: "kroki", agent: "jarvo", przebieg_id: "t", kroki: [{ ts: 1, narzedzie: id }] });
  o.os.pozycje[0] = kroki("k1");
  Object.defineProperty(o.el, "scrollHeight", { get: () => o.narysowane().length * 60 });
  o.el.scrollTo = () => { o.el.scrollTop = Math.max(0, o.el.scrollHeight - 600); };
  o.rysuj();
  o.rysuj();
  o.przewin(120);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "k1");
  o.przewin(90);
  const ile = o.narysowane().length, odDolu = () => o.el.scrollHeight - o.el.clientHeight - o.el.scrollTop;
  const miejsce = odDolu();
  o.os.laduje = true;
  o.rysuj();
  o.os.laduje = false;
  o.os.pozycje.unshift(p("pytanie", { rodzaj: "wlasciciel" }), p("a0", { agent: "jarvo", przebieg_id: "t" }), kroki("k0"));
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "a0");
  assert.strictEqual(o.narysowane().length, ile);
  assert.strictEqual(odDolu(), miejsce);
  assert.strictEqual(o.miejsce("m2"), 30);
});

test("Strona pobiera się jeszcze w rozpędzie, a duża porcja dochodzi kilka ekranów przed krawędzią", () => {
  const o = oknoWatku();
  o.os.pozycje.length = 5;
  o.el.scrollHeight = 7600;
  o.el.scrollTo = () => { o.el.scrollTop = 7000; };
  o.rysuj();
  o.przewin(5500);
  assert.strictEqual(o.pobrania(), 1);
  o.os.laduje = true;
  o.rysuj();
  o.os.laduje = false;
  o.os.pozycje.unshift(...Array.from({ length: 30 }, (_, i) => p(`s${i}`, { przebieg_id: `p_s${i}` })));
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m0");
  o.przewin(2200);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "s6");
});

test("Na górze spóźniona strona od razu odsłania porcję bez kolejnego ruchu, także przy oszczędzaniu danych", () => {
  for (const oszczednie of [true, false]) {
    const o = oknoWatku();
    o.stan.oszczednie = oszczednie;
    o.os.pozycje.length = 5;
    o.rysuj();
    o.przewin(1200);
    assert.strictEqual(o.pobrania(), 1);
    o.os.laduje = true;
    o.rysuj();
    o.przewin(0);
    o.os.pozycje.unshift(...Array.from({ length: 60 }, (_, i) => p(`s${i}`, { przebieg_id: `s${i}` })));
    o.os.laduje = false;
    o.os.przed = "druga";
    o.rysuj();
    o.rysuj();
    assert.strictEqual(o.narysowane()[0], "s36");
    assert.strictEqual(o.miejsce("m0"), 0);
    assert.strictEqual(o.pobrania(), 1);
    if (oszczednie) {
      o.gora();
      o.rysuj();
      assert.strictEqual(o.narysowane()[0], "s36");
    }
  }
});

test("Na górze dotknięcie nie pobiera historii, a kliknięcie „Wcześniejsze” pobiera tylko raz", () => {
  for (const pointerType of ["touch", "mouse"]) {
    const o = oknoWatku();
    o.os.pozycje.length = 5;
    o.rysuj();
    o.przewin(0);
    o.os.laduje = true;
    o.rysuj();
    o.os.laduje = false;
    o.rysuj();
    o.minelo(3100); // wolno już ponowić nieudany odczyt
    o.klasa("j-watek-s").onPointerDown({ pointerType, pointerId: 1, button: 0 });
    o.wskaznik("pointerup");
    o.rysuj();
    assert.strictEqual(o.pobrania(), 1);
    o.klasa("j-link j-wczesniej").onClick();
    o.rysuj();
    assert.strictEqual(o.pobrania(), 2);
  }
});

test("Schowanie karty przy górze nie pobiera strony ani nie montuje porcji po nadejściu danych", () => {
  const o = oknoWatku();
  o.os.pozycje.length = 5;
  o.rysuj();
  o.klasa("j-watek-s").onPointerDown({ pointerType: "mouse", pointerId: 1, button: 0 });
  o.przewin(0);
  o.okno.hidden = true;
  o.wskaznik("visibilitychange");
  o.rysuj();
  assert.strictEqual(o.pobrania(), 0);
  o.os.pozycje.unshift(p("starsza", { rodzaj: "wlasciciel" }));
  o.rysuj();
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m0");
});

test("Puszczenie suwaka u góry bez kolejnego scroll odkrywa zapas albo pobiera stronę", () => {
  for (const wPamieci of [false, true]) {
    const o = oknoWatku();
    o.stan.oszczednie = true;
    if (!wPamieci) o.os.pozycje.length = 5;
    o.rysuj();
    o.klasa("j-watek-s").onPointerDown({ pointerType: "mouse", pointerId: 1, button: 0 });
    o.przewin(0);
    o.rysuj();
    assert.strictEqual(o.pobrania(), 0);
    o.wskaznik("pointerup");
    o.rysuj();
    o.rysuj();
    if (wPamieci) assert.strictEqual(o.narysowane()[0], "m8");
    else assert.strictEqual(o.pobrania(), 1);
  }
});

test("Zniknięcie ostatniej pozycji nad oknem podczas doczytywania nie blokuje przycisku historii", () => {
  for (const klik of [false, true]) {
    const o = oknoWatku();
    o.os.pozycje.length = 9;
    o.os.pozycje[0] = { id: "k", rodzaj: "kompresja", ts: 1 };
    const wczesniej = () => o.klasa("j-link j-wczesniej").onClick();
    o.rysuj();
    assert.strictEqual(o.narysowane()[0], "m1");
    if (klik) wczesniej(); else o.gora();
    o.os.pozycje.shift();
    o.rysuj();
    assert.strictEqual(o.narysowane()[0], "m1");
    assert.strictEqual(o.pobrania(), 0);
    wczesniej();
    assert.strictEqual(o.pobrania(), 1);
  }
});

test("Brak sieci: sześćdziesiąt przewinięć wysyła tylko jedno żądanie, przycisk nie czeka", () => {
  const o = oknoWatku();
  o.os.pozycje.length = 5;
  o.rysuj();
  for (let i = 0; i < 60; i++) {
    o.przewin(1600 - i * 10);
    o.os.laduje = true;
    o.rysuj();
    o.os.laduje = false;
    o.rysuj();
    o.minelo(16);
  }
  assert.strictEqual(o.pobrania(), 1);
  o.klasa("j-link j-wczesniej").onClick();
  assert.strictEqual(o.pobrania(), 2);
  o.rysuj();
  o.minelo(3000);
  o.przewin(900);
  assert.strictEqual(o.pobrania(), 3);
});

test("Wolny błąd na górze nie ponawia sam żądania, kolejne przerwy liczą się od końca błędu", () => {
  const o = oknoWatku();
  o.os.pozycje.length = 5;
  o.rysuj();
  const doGory = () => { o.przewin(50); o.przewin(0); };
  const blad = () => {
    o.os.laduje = true;
    o.rysuj();
    o.minelo(7000);
    o.os.laduje = false;
    o.rysuj();
  };
  o.przewin(0);
  let ile = 1;
  for (const ms of [3000, 6000, 12000, 24000, 48000, 60000, 60000]) {
    blad();
    assert.strictEqual(o.pobrania(), ile);
    o.minelo(ms - 1);
    doGory();
    assert.strictEqual(o.pobrania(), ile);
    o.minelo(1);
    doGory();
    assert.strictEqual(o.pobrania(), ++ile);
  }
  blad();
  o.klasa("j-link j-wczesniej").onClick();
  assert.strictEqual(o.pobrania(), ++ile);
  blad();
  o.minelo(3000);
  doGory();
  assert.strictEqual(o.pobrania(), ile + 1);
});

test("Nowy kursor bez nowego dymku pozwala od razu przewinąć do następnej strony", () => {
  const o = oknoWatku();
  o.os.pozycje.length = 5;
  o.rysuj();
  o.przewin(1200);
  assert.strictEqual(o.pobrania(), 1);
  o.os.laduje = true;
  o.rysuj();
  o.os.laduje = false;
  o.os.przed = "starsza";
  o.rysuj();
  o.przewin(950);
  assert.strictEqual(o.pobrania(), 2);
});

test("Zapas kończy się po dziesięciu ekranach, w oszczędnym nie rusza i nie pobiera stron na dole", () => {
  const o = oknoWatku();
  o.el.scrollHeight = 8000;
  o.el.scrollTo = () => { o.el.scrollTop = 7400; };
  o.rysuj();
  const sprzataj = o.zapas();
  o.minelo(1000);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m32");
  o.przewin(5600);
  o.przeciecie(true);
  o.przeciecie(false);
  o.minelo(500);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m32");
  sprzataj();
  o.stan.oszczednie = true;
  o.gora();
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m32");
  o.przewin(3500);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m8");
  const k = oknoWatku();
  k.os.pozycje.length = 5;
  k.rysuj();
  k.gora();
  assert.strictEqual(k.pobrania(), 0);
});

test("Zapas nad osią czeka do końca rozpędu i nie dochodzi po schowaniu rozmowy", () => {
  const o = oknoWatku();
  o.el.scrollHeight = 6500;
  o.el.scrollTo = () => { o.el.scrollTop = 5900; };
  o.rysuj();
  const pierwsza = o.narysowane()[0], sprzataj = o.zapas();
  o.minelo(250);
  o.przewin(5600);
  o.minelo(100);
  o.przewin(5400);
  o.minelo(100);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], pierwsza);
  o.minelo(100);
  o.rysuj();
  sprzataj();
  assert.notStrictEqual(o.narysowane()[0], pierwsza);
  const druga = o.narysowane()[0], schowaj = o.zapas();
  o.przewin(5100);
  o.minelo(50);
  schowaj();
  o.minelo(500);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], druga);
});

test("Każda porcja czeka na ciszę po montażu, pisaniu i wzroście odpowiedzi także bez wolnych klatek", () => {
  for (const bezIdle of [false, true]) {
    const o = oknoWatku();
    if (bezIdle) delete o.okno.requestIdleCallback;
    o.rysuj();
    o.gora();
    o.rysuj();
    const sprzataj = o.zapas();
    const czeka = () => {
      o.minelo(100);
      o.rysuj();
      assert.strictEqual(o.narysowane()[0], "m28");
    };
    czeka();
    o.klasa("j-dok").onKeyDownCapture();
    czeka();
    o.klasa("j-dok").onInputCapture();
    czeka();
    o.el.scrollHeight += 180;
    o.rosnie("m39", 240);
    czeka();
    o.minelo(150);
    o.minelo(50);
    o.rysuj();
    assert.strictEqual(o.narysowane()[0], "m24");
    sprzataj();
  }
});

test("Chwycony suwak nie powiększa okna, ale ruch palcem w tym samym miejscu tak", () => {
  for (const pointerType of ["mouse", "pen", "touch"]) {
    const o = oknoWatku();
    o.rysuj();
    const sprzataj = o.zapas();
    o.klasa("j-watek-s").onPointerDown({ pointerType, pointerId: 1, button: 0 });
    o.przewin(1200);
    o.minelo(600);
    o.rysuj();
    assert.strictEqual(o.narysowane()[0], pointerType === "touch" ? "m8" : "m32");
    o.wskaznik("pointerup");
    if (pointerType !== "touch") {
      o.minelo(200);
      o.rysuj();
      assert.strictEqual(o.narysowane()[0], "m28");
    }
    sprzataj();
  }
});

test("Po zgubionym puszczeniu rysika nowy chwyt i uniesienie końcówki odblokowują zapas", () => {
  const o = oknoWatku();
  o.rysuj();
  const sprzataj = o.zapas(), pole = o.klasa("j-watek-s");
  for (const pointerId of [7, 9]) pole.onPointerDown({ pointerType: "pen", pointerId, button: 0 });
  o.minelo(500);
  o.wskaznik("pointermove", 9, { pointerType: "pen", buttons: 0 });
  o.minelo(200);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m28");
  sprzataj();
});

test("Po zgubieniu pointerup suwaka kółko, powrót do okna i ruch myszy odblokowują historię", () => {
  for (const typ of ["wheel", "pointermove", "scroll", "blur", "visibilitychange"]) {
    const o = oknoWatku();
    o.rysuj();
    o.klasa("j-watek-s").onPointerDown({ pointerType: "mouse", pointerId: 1, button: 0 });
    o.wskaznik("scroll");
    o.wskaznik("pointermove", 1, { pointerType: "mouse", buttons: 1 });
    o.przewin(1200);
    o.rysuj();
    assert.strictEqual(o.narysowane()[0], "m32");
    o.wskaznik(typ, 1, { buttons: 0 });
    o.przewin(900);
    o.rysuj();
    assert.strictEqual(o.narysowane()[0], "m8", typ);
  }
});

test("Prawy przycisk nie blokuje zapasu, pierwszy palec kolejnego gestu zastępuje zgubiony dotyk", () => {
  for (const mysz of [true, false]) {
    const o = oknoWatku();
    o.rysuj();
    const pole = o.klasa("j-watek-s"), sprzataj = o.zapas();
    if (mysz) pole.onPointerDown({ pointerType: "mouse", pointerId: 1, button: 2 });
    else {
      pole.onPointerDown({ pointerType: "touch", isPrimary: true, pointerId: 2 });
      o.minelo(500);
      pole.onPointerDown({ pointerType: "touch", isPrimary: true, pointerId: 3 });
      o.wskaznik("pointerup", 3);
    }
    o.minelo(500);
    o.rysuj();
    assert.strictEqual(o.narysowane()[0], "m28");
    sprzataj();
  }
});

test("Menu systemowe po przytrzymaniu tekstu na telefonie zwalnia zapas bez pointerup", () => {
  const o = oknoWatku();
  o.rysuj();
  const sprzataj = o.zapas();
  o.klasa("j-watek-s").onPointerDown({ pointerType: "touch", isPrimary: true, pointerId: 7 });
  o.minelo(800);
  o.wskaznik("contextmenu");
  o.minelo(200);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m28");
  sprzataj();
});

test("Przytrzymanie na osi wstrzymuje zapas do puszczenia ostatniego palca i chwili ciszy", () => {
  const o = oknoWatku();
  o.rysuj();
  const sprzataj = o.zapas(), pole = o.klasa("j-watek-s");
  pole.onPointerDown({ pointerId: 1 });
  pole.onPointerDown({ pointerId: 2 });
  o.minelo(1000);
  o.wskaznik("pointercancel", 2);
  o.minelo(500);
  o.wskaznik("pointerup");
  o.minelo(100);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m32");
  o.minelo(100);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m28");
  sprzataj();
});

test("Na dół wstrzymuje zapas także przed pierwszą klatką animacji", () => {
  const o = oknoWatku();
  o.el.scrollHeight = 6200;
  o.el.scrollTo = ({ behavior }) => { if (behavior !== "smooth") o.el.scrollTop = 5600; };
  o.rysuj();
  o.przewin(5100);
  o.rysuj();
  o.minelo(500);
  const sprzataj = o.zapas();
  o.klasa("j-dodolu").onClick();
  o.minelo(80);
  o.przewin(5300);
  o.minelo(100);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m32");
  o.przewin(5600);
  o.minelo(200);
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m28");
  sprzataj();
});

test("Zajęta przeglądarka uzupełnia zapas między gestami, nie dopiero przy kolejnym dotknięciu", () => {
  const o = oknoWatku(null, true);
  o.rysuj();
  const pierwsza = o.narysowane()[0], sprzataj = o.zapas();
  o.minelo(500);
  o.rysuj();
  sprzataj();
  assert.notStrictEqual(o.narysowane()[0], pierwsza);
});

test("Spóźnione żądanie starszych wiadomości nie pobiera strony po odpięciu rozmowy", () => {
  const o = oknoWatku();
  o.os.pozycje.length = 1;
  o.rysuj();
  const wczesniej = o.klasa("j-link j-wczesniej").onClick;
  o.klasa("j-watek-s").ref.current = null;
  wczesniej();
  assert.strictEqual(o.pobrania(), 0);
});

test("Pierwszy ruch po cichym dołożeniu na dole zakłada kotwicę dla obrazu nad widokiem", () => {
  const o = oknoWatku();
  o.os.pozycje.length = 12;
  o.wysokosci.m11 = 720;
  Object.defineProperty(o.el, "scrollHeight", { get: () => o.narysowane().reduce((s, id) => s + (o.wysokosci[id] ?? 60), 0) });
  o.el.scrollTo = () => { o.el.scrollTop = o.el.scrollHeight - o.el.clientHeight; };
  o.rysuj();
  o.gora();
  o.rysuj();
  assert.strictEqual(o.narysowane()[0], "m0");
  o.przewin(270);
  assert.strictEqual(o.pobrania(), 1);
  const y = o.miejsce("m5");
  o.rosnie("m0", 400);
  assert.strictEqual(o.miejsce("m5"), y);
});

test("Doczytanie starszych wiadomości zostawia pierwszy widoczny dymek w tym samym miejscu ekranu", () => {
  const o = oknoWatku();
  const czytany = () => o.narysowane().find((id) => o.miejsce(id) + 60 > 0);
  const wczesniej = () => o.klasa("j-link j-wczesniej").onClick();
  Object.defineProperty(o.el, "scrollHeight", { get: () => o.narysowane().reduce((s, id) => s + (o.wysokosci[id] ?? 60), 0) });
  o.rysuj();
  o.rysuj();                                                        // okno krótsze niż ekran dobiera drugą część
  o.przewin(90);
  while (o.klasa("j-link j-wczesniej") && !o.pobrania()) {          // najpierw z pamięci, potem z serwera
    const id = czytany(), y = o.miejsce(id);
    wczesniej();
    o.os.laduje = !!o.pobrania();
    o.rysuj();
    assert.strictEqual(o.miejsce(id), y);
    if (!o.pobrania()) o.przewin(90);
  }
  o.przewin(20);                                                    // właściciel przewija dalej w trakcie pobierania
  const id = czytany(), y = o.miejsce(id);
  o.os.laduje = false;
  o.os.pozycje.unshift(...Array.from({ length: 30 }, (_, i) => p(`s${i}`, { przebieg_id: `s${i}` })));
  o.wysokosci.m39 = 400;                                            // odpowiedź na dole rośnie w tej samej chwili
  o.rysuj();
  assert.strictEqual(o.miejsce(id), y);
  o.gora();                                                         // po wyhamowaniu dochodzą dymki z pobranej strony
  o.rysuj();
  assert.ok(o.narysowane().includes("s29"));
  assert.strictEqual(o.miejsce(id), y);
  o.rosnie("s29", 340);                                             // obraz nad ekranem dostaje wysokość
  assert.strictEqual(o.miejsce(id), y);
  o.przewin(o.el.scrollTop - 30);
  o.rosnie("s28", 500);
  assert.strictEqual(o.miejsce(id), y + 30);
  o.przewin(o.el.scrollTop + 30);
  o.rosnie("m38", 200);                                             // zmiana pod ekranem niczego nie przesuwa
  assert.strictEqual(o.miejsce(id), y);
});

test("Pilne dołożenie nie poprawia pozycji po kotwiczeniu przeglądarki o ułamek piksela", () => {
  const o = oknoWatku();
  o.rysuj();
  o.przewin(120);
  o.wysokosci.m8 = 60.75;
  o.el.scrollTop += 24 * 60;  // przeglądarka już utrzymała pozycję z dokładnością do piksela
  const przed = o.el.scrollTop;
  o.rysuj();
  o.rosnie("m8", 60.75);
  assert.strictEqual(o.el.scrollTop, przed);
});

test("Trzydzieści cichych porcji nie sumuje zaokrągleń położenia tekstu", () => {
  const o = oknoWatku();
  let t = 0;
  Object.defineProperty(o.el, "scrollTop", { get: () => t, set: (x) => { t = Math.round(x); } });
  o.el.clientHeight = 1000;
  o.el.scrollTo = () => { t = 300; };
  o.os.pozycje = Array.from({ length: 160 }, (_, i) => p(`m${i}`, { przebieg_id: `p${i}` }));
  for (const x of o.os.pozycje) o.wysokosci[x.id] = 60.1;
  o.wysokosci.m159 = 880;
  Object.defineProperty(o.el, "scrollHeight", { get: () => Math.round(880 + (o.narysowane().length - 1) * 60.1) });
  o.rysuj();
  o.przewin(120);
  o.rysuj();
  const y = o.miejsce("m155");
  for (let i = 0; i < 30; i++) {
    o.gora();
    o.rysuj();
    o.przewin(t); // własne zdarzenie scroll po korekcie
    assert.ok(Math.abs(o.miejsce("m155") - y) < 1, `porcja ${i + 1}`);
  }
  assert.strictEqual(o.narysowane()[0], "m8");
});

test("Dołożenie zapasu trzyma dół przed malowaniem także bez kotwiczenia przeglądarki", () => {
  const o = oknoWatku();
  o.el.scrollTo = () => { o.el.scrollTop = o.el.scrollHeight - o.el.clientHeight; };
  o.rysuj();
  o.gora();
  o.el.scrollHeight += 240;
  o.el.clientHeight -= 100;
  o.rysuj();
  assert.strictEqual(o.el.scrollTop, o.el.scrollHeight - o.el.clientHeight);
  assert.ok(!o.klasa("j-dodolu"));
});

test("Odpowiedź pisana na dole nie ściąga widoku po kliknięciu „Wcześniejsze”, a samo dociąganie dalej ją śledzi", () => {
  for (const klik of [true, false]) {
    const o = oknoWatku(), dol = () => Math.max(0, o.el.scrollHeight - 600);
    Object.defineProperty(o.el, "scrollHeight", { get: () => o.narysowane().reduce((s, id) => s + (o.wysokosci[id] ?? 60), 0) });
    o.el.scrollTo = () => { o.el.scrollTop = dol(); };
    o.os.pozycje.length = 5;
    if (!klik) o.wysokosci.m4 = 500;
    o.rysuj();
    if (klik) o.klasa("j-link j-wczesniej").onClick();
    else { o.przewin(0); o.przewin(dol()); }                        // powrót na dół w czasie pobierania
    assert.strictEqual(o.pobrania(), 1);
    o.os.laduje = true;
    o.rysuj();
    o.rosnie("m4", 700);                                            // agent pisze w trakcie pobierania
    if (!klik) assert.strictEqual(o.el.scrollTop, dol());
    o.os.laduje = false;
    o.os.pozycje.unshift(...Array.from({ length: 30 }, (_, i) => p(`s${i}`, { przebieg_id: `s${i}` })));
    o.rysuj();
    if (klik) assert.strictEqual(o.miejsce("m0"), 0);
    else assert.strictEqual(o.el.scrollTop, dol());
    o.rosnie("m4", 900);                                            // i pisze dalej
    if (klik) assert.strictEqual(o.miejsce("m0"), 0);
    else assert.strictEqual(o.el.scrollTop, dol());
    o.rysuj();
    assert.strictEqual(!!o.klasa("j-dodolu"), klik);                // „Na dół” tylko, gdy dół jest poza ekranem
  }
});

// 27.12 właściciel: „jest jakiś dziwny wróć do zadań i to wraca randomowo do tekstu”
test("Wróć do zadań: nagłówek bloku staje pod górną krawędzią i zostaje tam, gdy zmienia się treść nad nim i pod nim", () => {
  for (const [ile, miejsceZ] of [[40, 3], [40, 26], [14, 3]]) {     // nad oknem osi, w oknie, krótka rozmowa z blokiem przy dole
    const o = oknoWatku();
    let t = 0;
    const suma = () => o.narysowane().reduce((s, id) => s + (o.wysokosci[id] ?? 60), 0), dol = () => Math.max(0, suma() - 600);
    Object.defineProperty(o.el, "scrollHeight", { get: suma });
    Object.defineProperty(o.el, "scrollTop", { get: () => t, set: (v) => { t = Math.max(0, Math.min(v, dol())); } });
    o.el.scrollTo = () => { t = dol(); };
    o.os.pozycje.length = ile;
    o.os.pozycje.splice(miejsceZ, 0, { id: "z", rodzaj: "zespol", karty: [], pidy: [] });
    o.wysokosci.z = 36;
    const zdarzenie = () => o.klasa("j-watek-s").onScroll({ currentTarget: o.el });
    let otwarte = 0;
    const otworz = () => { otwarte++; };
    const skocz = () => o.pasek().pokazZespol("z", otworz);
    o.rysuj(); o.rysuj();
    zdarzenie();
    skocz();
    o.rysuj(); o.rysuj();
    zdarzenie();
    assert.strictEqual(otwarte, 1);
    o.rosnie("z", 200);                                             // blok rozwija się dopiero po przewinięciu
    zdarzenie();
    // na samym początku narysowanej osi nad blokiem nie ma jeszcze czego odsłonić
    const stoi = o.narysowane()[0] === "z" ? 0 : 24;
    assert.strictEqual(o.miejsce("z"), stoi, `${ile}/${miejsceZ}`);
    o.rosnie(o.narysowane().at(-1), 700);                           // agent pisze na dole
    zdarzenie();
    assert.strictEqual(o.miejsce("z"), stoi);
    while (o.narysowane()[0] !== "m0") { o.gora(); o.rysuj(); zdarzenie(); }
    assert.strictEqual(o.pobrania(), 0);                            // sam skok nie pobiera historii
    o.os.laduje = true;
    o.rysuj();
    o.os.laduje = false;
    o.os.pozycje.unshift(...Array.from({ length: 30 }, (_, i) => p(`s${i}`, { przebieg_id: `s${i}` })));
    o.rysuj();
    o.gora();
    o.rysuj();
    zdarzenie();
    o.rosnie("s29", 340);                                           // obraz nad blokiem dostaje wysokość
    zdarzenie();
    assert.strictEqual(o.miejsce("z"), 24);
    o.przewin(t + 90);                                              // właściciel przewija sam: skok już nie trzyma
    o.rosnie(o.narysowane().at(-1), 900);
    assert.strictEqual(o.miejsce("z"), -66);
  }
});

function widokiRozmow() {
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  const stan = { rozmowcy: [], aplikacje: [] }, pamiec = { current: [] };
  const ctx = vm.createContext({ window: { addEventListener() {} }, document: { addEventListener() {} }, T,
    React: { Activity: "Activity", Component: class { constructor(p) { this.props = p; } } },
    useRef: () => pamiec, useSklep: (f) => f(stan), plytko,
    html: htm.bind((typ, props, ...dzieci) => ({ typ, ...props, dzieci })) });
  const kod = ["20-ui.js", "90-app.js"].map((p) => fs.readFileSync(path.join(SRC, p), "utf8")).join("\n");
  return { stan, ...vm.runInContext(kod + "\n;({ Rozmowy, WidokRozmowcy, OslonaWidoku })", ctx) };
}

test("Błąd schowanej rozmowy nie zastępuje otwartej komunikatem błędu", () => {
  const { Rozmowy, WidokRozmowcy, OslonaWidoku } = widokiRozmow();
  Rozmowy({ klucz: "a" });
  const render = (x) => {
    if (Array.isArray(x)) return x.map(render).join("");
    if (!x?.typ) return "";
    if (x.typ === WidokRozmowcy) {
      if (x.klucz === "a") throw Error("błąd starego widoku");
      return x.klucz;
    }
    if (x.typ === OslonaWidoku) {
      const o = new OslonaWidoku({ ...x, children: x.dzieci });
      try { return render(o.render()); } catch (e) {
        Object.assign(o.state, OslonaWidoku.getDerivedStateFromError(e));
        return render(o.render());
      }
    }
    const wynik = render(x.dzieci);
    return x.mode === "hidden" ? "" : wynik;
  };
  assert.strictEqual(render({ typ: OslonaWidoku, dzieci: Rozmowy({ klucz: "b" }) }), "b");
});

test("Rozmowa na zapas stoi schowana na ekranie startu, a wejście odsłania ten sam widok", () => {
  const { stan, Rozmowy } = widokiRozmow();
  const widoki = (klucz) => (Rozmowy({ klucz }).dzieci || Rozmowy({ klucz })).flat(9).filter((x) => x?.typ === "Activity").map((x) => [x.key, x.mode]);
  eq(widoki(null), []);
  stan.rozmowa_zapas = "f:jarvo";
  eq(widoki(null), [["f:jarvo", "hidden"]]);
  eq(widoki("f:jarvo"), [["f:jarvo", "visible"]]);
  eq(widoki("f:web"), [["f:web", "visible"], ["f:jarvo", "hidden"]]);
});

test("Aplikacja osadzona po wczytaniu rozmówców nie zostawia drugiej kopii w pamięci", () => {
  const { stan, Rozmowy, WidokRozmowcy } = widokiRozmow();
  const klucze = (x) => Array.isArray(x) ? x.flatMap(klucze) : x?.typ === WidokRozmowcy ? [x.klucz] : x?.dzieci ? klucze(x.dzieci) : [];
  const otworz = (klucz) => klucze(Rozmowy({ klucz }));
  otworz("a");
  stan.rozmowcy = [{ klucz: "a", cel: "gra" }, { klucz: "b", cel: "poczta" }];
  stan.aplikacje = [{ agent: "gra" }];
  eq(otworz("a"), ["a"]);
  eq(otworz("b"), ["b"]);
  stan.aplikacje.push({ agent: "poczta" });
  eq(otworz("a"), ["a"]);
});

test("Pusty przyrost bez tablicy pozycji nie usuwa wiadomości ani nie zmienia widoku", () => {
  const os = Os.osStrona(null, { pozycje: [p("a")], po: "k" });
  for (const odp of [{ po: "k" }, { po: "k", pozycje: null }]) {
    assert.strictEqual(Os.osStrona(os, odp, "po"), os);
  }
  const inna = p("a", { kroki: [{ wynik: { tekst: "nowy" } }] });
  const stara = Os.osStrona(null, { pozycje: [p("a", { kroki: [{ wynik: { tekst: "stary" } }] })], po: "k" });
  eq(Os.osStrona(stara, { po: "k", pozycje: [inna] }, "po").pozycje, [inna]);
});

test("Powrót do schowanej rozmowy nie pokazuje starego przycisku Na dół podczas doczytywania", () => {
  const o = oknoWatku();
  o.rysuj();
  const przewin = o.klasa("j-watek-s").onScroll;
  przewin({ currentTarget: o.el });
  o.el.scrollTop = 500;
  przewin({ currentTarget: o.el });
  o.rysuj();
  assert.ok(o.klasa("j-dodolu"));
  o.schowaj();
  o.os.laduje = true;
  o.rysuj();
  assert.ok(!o.klasa("j-dodolu"));
  o.os.laduje = false;
  o.rysuj();
  assert.strictEqual(o.el.scrollTop, o.el.scrollHeight - o.el.clientHeight);
});

// Mały React do komponentów ze stanem: haki pamiętają wartości, efekty patrzą na zależności, a komponent rysuje się
// ponownie tylko po zmianie stanu albo wartości wybranej ze sklepu (jak useSyncExternalStore), nie przy każdej zmianie sklepu.
function miniReact(magazyn, komponent) {
  const schowki = [], efekty = [], wybory = new Set();
  let i = 0, e = 0, brudny = true;
  const zapamietaj = (v) => { const n = i++; return schowki[n] || (schowki[n] = v()); };
  const efekt = (uklad) => (f, od) => {
    const n = e++, p = efekty[n];
    efekty[n] = { uklad, f, od, sprzatnij: p?.sprzatnij, nowy: p?.nowy || !p || !od || od.some((x, j) => !Object.is(x, p.od[j])) };
  };
  const haki = {
    React: { memo: (f) => f, Fragment: "F", useLayoutEffect: efekt(true) }, useEffect: efekt(false), useMemo: (f) => f(), useCallback: (f) => f,
    useRef: (v) => zapamietaj(() => ({ current: v })),
    useState: (v) => {
      const x = zapamietaj(() => ({ v: typeof v === "function" ? v() : v }));
      return [x.v, (n) => { const w = typeof n === "function" ? n(x.v) : n; if (!Object.is(w, x.v)) { x.v = w; brudny = true; } }];
    },
    useSklep: (f, rowne = Object.is) => {
      const x = zapamietaj(() => ({}));
      Object.assign(x, { f, rowne, w: f(magazyn.stan()) });
      wybory.add(x);
      return x.w;
    },
  };
  const rysuj = (poRysowaniu = () => {}) => {
    while (brudny || [...wybory].some((x) => !x.rowne(x.w, x.f(magazyn.stan())))) {
      brudny = false; i = e = 0; wybory.clear();
      poRysowaniu(komponent());
      for (const uklad of [true, false]) for (const x of efekty) if (x.uklad === uklad && x.nowy) { x.sprzatnij?.(); x.nowy = false; x.sprzatnij = x.f(); }
    }
  };
  return { haki, rysuj };
}
const drzewoHtm = (x) => (Array.isArray(x) ? x.flatMap(drzewoHtm) : x?.typ != null ? [x, ...x.dzieci.flatMap(drzewoHtm)] : [x]);

for (const jezyk of ["pl", "en"]) test(`Cofnięty wybór „Do:” na starcie od razu znika z pola i wiadomość idzie do Jarva (${jezyk})`, () => {
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  T.wymus = jezyk;
  try {
    for (const [zapisany, cofnij] of [
      ["web", (w) => w.pole.onKeyDown({ key: "Escape", preventDefault() {} })],
      ["web", (w) => w.chip().find((x) => x?.props?.class === "j-do-x").props.onClick()],
      ["~czat", (w) => w.chip({ otwarte: true }).find((x) => x?.typ === "li" && x.props["data-agent"] === "jarvo").props.onClick()],
    ]) {
      const agenci = { jarvo: { name: "jarvo" }, web: { name: "web" } };
      const magazyn = utworzSklep({ ...stanPoczatkowy(), agenci, kolejnosc: ["jarvo", "web"], szkice: { nowa: { tekst: "Cześć" } } });
      const pamiec = { "jarvo.do.v1": zapisany }, wyslane = [], w = {};
      const h = htm.bind((typ, props, ...dzieci) => ({ typ, props: props || {}, dzieci }));
      let Kompozytor, Chip;
      const r = miniReact(magazyn, () => Kompozytor({ start: true }));
      const ctx = vm.createContext({ ...r.haki, T, Pisanie, Wzmianki, Komendy, Os, sklep: magazyn, useIdJarvo: () => "k", html: h, cx: () => "",
        Pamiec: { wez: (k, d) => pamiec[k] ?? d, daj: (k, v) => { if (v == null) delete pamiec[k]; else pamiec[k] = v; } },
        crypto: { getRandomValues: (b) => b }, api: { szkic() {} }, poufnySzkic: () => false, requestAnimationFrame() {}, setTimeout: () => 0, clearTimeout() {},
        window: { addEventListener() {}, removeEventListener() {} }, document: { addEventListener() {}, removeEventListener() {} }, nazwaAgenta: (a) => a,
        akcje: { wyslij: (x) => wyslane.push(x) }, Awatar: 0, MenuKomend: 0, useWarstwa() {}, rolaAgenta: () => "", uchwytAgenta: (a) => a.name, Leniwy: 0, Przycisk: 0, Ikona: 0, Spinner: 0 });
      ({ Kompozytor, Chip } = vm.runInContext(zrodloStartu("33-kompozytor.js") + "\n;({ Kompozytor, Chip: ChipAdresata })", ctx));
      const rysuj = () => r.rysuj((x) => {
        const d = drzewoHtm(x);
        w.pole = d.find((y) => y?.typ === "textarea").props;
        w.pole.ref.current = null;
        w.propsChipa = d.find((y) => y?.typ === Chip).props;
      });
      // chip liczony osobno, z własnym stanem listy
      w.chip = ({ otwarte = false } = {}) => {
        const stary = { useState: ctx.useState, useRef: ctx.useRef, useEffect: ctx.useEffect, uklad: ctx.React.useLayoutEffect };
        Object.assign(ctx, { useState: (v) => [v === false ? otwarte : v, () => {}], useRef: (current) => ({ current }), useEffect() {} });
        ctx.React.useLayoutEffect = () => {};
        const d = drzewoHtm(Chip(w.propsChipa));
        ctx.React.useLayoutEffect = stary.uklad;
        delete stary.uklad;
        Object.assign(ctx, stary);
        return d;
      };
      rysuj();
      assert.ok(w.propsChipa.wybor.zrodlo === "wybor" || w.propsChipa.baza === "~czat", "wybór z tego urządzenia obowiązuje");
      cofnij(w);
      rysuj();
      eq([w.propsChipa.wybor.agenci, w.propsChipa.wybor.zrodlo, w.propsChipa.baza], [["jarvo"], null, "jarvo"]);
      w.pole.onKeyDown({ key: "Enter", preventDefault() {} });
      eq(wyslane.map((x) => [x.tekst, x.adresaci, x.czat]), [["Cześć", null, false]]);
    }
  } finally { T.wymus = null; }
});

// Przerwa w sieci przy otwieraniu rozmowy: po udanym odczycie widać rozmowę na dole, a obserwatory patrzą na nowe węzły
for (const jezyk of ["pl", "en"]) ASYNC_AKT.push(async () => {
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  const magazyn = utworzSklep({ ...stanPoczatkowy(), watki: { w: { nieprzeczytane: 0 } } });
  const pozycje = Array.from({ length: 40 }, (_, i) => ({ id: `m${i}`, rodzaj: "agent", agent: "jarvo", ts: i, przebieg_id: `p${i}`, tekst: "tekst\n".repeat(20) }));
  const slowa = (k) => SLOWNIK[jezyk][k] || k, blad = Object.assign(new Error("siec"), { status: 0, tekst: () => slowa("blad.siec") });
  const haki = {}, obserwowane = { ro: new Set(), io: new Set() };
  const obserwator = (z) => class { observe(el) { this.el = el; z.add(el); } disconnect() { z.delete(this.el); } };
  let siec = false, drzewo = [], Watek;
  const wezel = (nazwa) => ({ nazwa, scrollHeight: 5000, clientHeight: 600, scrollTop: 0, scrollTo({ top }) { this.scrollTop = top - 600; }, children: [],
    querySelector: () => null, getBoundingClientRect: () => ({ top: 0, bottom: 600 }) });
  const r = miniReact(magazyn, () => Watek({ id: "w" }));
  const Io = obserwator(obserwowane.io), Ro = obserwator(obserwowane.ro);
  const ctx = vm.createContext({ ...r.haki, Os, T: slowa, isPL: () => jezyk === "pl", plytko, sklep: magazyn, useKartyWatku() {}, czekaNaTak: () => false,
    performance, setTimeout, clearTimeout, Zasoby: { oszczednie: () => false },
    IntersectionObserver: Io, ResizeObserver: Ro, window: { IntersectionObserver: Io, ResizeObserver: Ro },
    document: { visibilityState: "visible", addEventListener() {}, removeEventListener() {} }, api: { rozmowy: {} }, Ruch: { zachowanie: () => "auto" },
    Strumien: { subskrybuj: () => new Promise(() => {}), naZdarzenie: (t, f) => { haki[t] = f; return () => {}; } },
    akcje: { dociagnijOs() {}, zapomnijWatek() {}, wczesniejsze() {}, otworzWatek: async () => {
      if (!siec) throw blad;
      magazyn.zmien("os", { w: { pozycje, przed: "k", po: "40" } });
    } },
    html: htm.bind((typ, props, ...dzieci) => ({ typ, props: props || {}, dzieci })), cx: (x) => x, nazwaAgenta: (a) => a,
    Pusto: "pusto", Spinner: 0, Ikona: 0, Przycisk: 0, Kompozytor: 0, Leniwy: "L", ElementOsi: "E", PasekPodagentow: 0 });
  Watek = vm.runInContext(zrodloStartu("31-watek.js") + "\n;Watek", ctx);
  const refy = new Map();
  const rysuj = () => r.rysuj((x) => {
    drzewo = drzewoHtm(x);
    // węzły, których nie ma na ekranie, znikają; nowe dostają nowy obiekt
    const teraz = new Set(drzewo.map((y) => y?.props?.ref).filter(Boolean));
    for (const ref of refy.keys()) if (!teraz.has(ref)) { ref.current = null; refy.delete(ref); }
    for (const y of drzewo) if (y?.props?.ref && !refy.has(y.props.ref)) refy.set(y.props.ref, y.props.ref.current = wezel(y.props.class));
  });
  const zdarzenie = async (f) => { f(); for (let i = 0; i < 10; i++) { rysuj(); await null; } rysuj(); };
  await zdarzenie(() => {});
  assert.strictEqual(drzewo[0].props.tytul, slowa("blad.siec"));
  siec = true;
  await zdarzenie(() => haki.reset());
  assert.ok(!drzewo.some((x) => x?.typ === "pusto"), "po udanym odczycie nie ma ekranu błędu");
  const widac = drzewo.filter((x) => x?.typ === "E").map((x) => x.props.x.id);
  assert.strictEqual(widac.at(-1), "m39");
  const pole = drzewo.find((x) => x?.props?.class === "j-watek-s").props;
  const scroller = pole.ref.current, tresc = drzewo.find((x) => x?.props?.class === "j-os").props.ref.current;
  assert.strictEqual(scroller.scrollTop, 4400);
  assert.ok(obserwowane.ro.has(tresc) || obserwowane.ro.has(scroller), "dół trzyma się przy nowej treści");
  scroller.scrollTop = 250;
  await zdarzenie(() => pole.onScroll({ currentTarget: scroller }));
  assert.ok(drzewo.some((x) => x?.typ === "E" && x.props.x.id === "m10"), "starsze wiadomości doczytują się przy przewijaniu");
  // rozmowa chwilowo niedostępna (404), mimo że jej treść jest już w pamięci: po powrocie też stoi na dole
  siec = false; blad.status = 404;
  await zdarzenie(() => haki.reset());
  assert.strictEqual(drzewo[0].typ, "pusto");
  siec = true;
  await zdarzenie(() => haki.reset());
  assert.strictEqual(drzewo.find((x) => x?.props?.class === "j-watek-s").props.ref.current.scrollTop, 4400);
});

test("PageUp w nowej rozmowie nie przechwytuje klawisza dla ukrytej osi", () => {
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  let pole, ukryta = 0, widoczna = 0, przejeto = 0;
  const stan = stanPoczatkowy();
  const ctx = vm.createContext({ React: { memo: (f) => f, useLayoutEffect() {} }, T, Pisanie, Wzmianki, Komendy, Os,
    useMemo: (f) => f(), useEffect() {}, useRef: (current) => ({ current }), useCallback: (f) => f, useState: (x) => [x, () => {}],
    sklep: { stan: () => stan }, useSklep: (f) => f(stan), Pamiec: { wez: () => null }, useIdJarvo: () => "k",
    crypto: { getRandomValues: (b) => b },
    document: { querySelector: () => ({ scrollBy() { ukryta++; } }) }, Ruch: { zachowanie: () => "auto" },
    html: htm.bind((typ, props) => { if (typ === "textarea") pole = props; }), cx: () => "", nazwaAgenta: (a) => a,
    MenuKomend: 0, Leniwy: 0, Przycisk: 0, Ikona: 0 });
  const Kompozytor = vm.runInContext(fs.readFileSync(path.join(SRC, "33-kompozytor.js"), "utf8") + "\n;Kompozytor", ctx);
  const nacisnij = (watek) => pole.onKeyDown({ key: "PageUp", currentTarget: { closest: () => watek }, preventDefault() { przejeto++; } });
  Kompozytor({ start: true });
  nacisnij(null);
  eq([ukryta, przejeto], [0, 0]);
  Kompozytor({ watek: "w" });
  nacisnij({ querySelector: () => ({ clientHeight: 500, scrollBy() { widoczna++; } }) });
  eq([ukryta, widoczna, przejeto], [0, 1, 1]);
});

for (const jezyk of ["pl", "en"]) test(`Schowana rozmowa pokazuje szkic z „Odpowiedz” w Aktualizacjach i „Edytuj” w Mózgu, a zapis go nie kasuje (${jezyk})`, () => {
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  const kernel = { klucz: "s:kernel", watek_id: "w1" };
  const zrodla = {
    raport: ["64-raporty.js", "odpowiedzNaRaport", (f) => f({ ts: 1765000000, profil: "jarvo", rodzaj: "x" }, kernel), /^> .*\n\n/],
    mozg: ["63-mozg.js", "mozgPoprosRozmowce", (f) => f("s:kernel", "plan.md"), jezyk === "pl" ? /^Zmiana w plan\.md: / : /^Change in plan\.md: /],
  };
  T.wymus = jezyk;
  for (const [zrodlo, nazwa, wywolaj, wzor] of Object.values(zrodla)) {
    const st = [], ef = [], zegary = new Map();
    let i = 0, e = 0, pole, nr = 0, brudny = false;
    const lokalny = utworzSklep({ ...stanPoczatkowy(), rozmowcy: [kernel], szkice: { w1: { tekst: "moje", pliki: [], ts: 1 } } });
    const zapamietaj = (v) => { const n = i++; return st[n] || (st[n] = v()); };
    const efekt = (uklad) => (f, od) => { const n = e++, p = ef[n]; ef[n] = { uklad, f, od, sprzatnij: p?.sprzatnij, nowy: !p || !od || od.some((x, j) => x !== p.od[j]) }; };
    const ctx = vm.createContext({ SLOWNIK: { pl: {}, en: {} }, Zasoby: { daj() {} }, Intl, T, Pisanie, Wzmianki, Komendy, Os, Czas, L: (p, a) => jezyk === "pl" ? p : a, isPL: () => jezyk === "pl",
      React: { memo: (f) => f, useLayoutEffect: efekt(true) }, useMemo: (f) => f(), useCallback: (f) => f, useEffect: efekt(false),
      useRef: (v) => zapamietaj(() => ({ current: v })),
      useState: (v) => { const x = zapamietaj(() => ({ v: typeof v === "function" ? v() : v })); return [x.v, (n) => { x.v = typeof n === "function" ? n(x.v) : n; brudny = true; }]; },
      sklep: lokalny, useSklep: (f) => f(lokalny.stan()), Pamiec: { wez: () => null, daj() {} }, useIdJarvo: () => "k", crypto: { getRandomValues: (b) => b },
      api: { szkic() {}, gotowosc() {} }, requestAnimationFrame() {}, window: { addEventListener() {}, removeEventListener() {} }, document: { body: {}, addEventListener() {} },
      setTimeout: (f, ms) => { zegary.set(++nr, [f, ms]); return nr; }, clearTimeout: (n) => zegary.delete(n), Fokus: { odloz() {} }, Trasa: { idz() {} },
      html: htm.bind((typ, props) => { if (typ === "textarea") pole = props; }), cx: () => "", nazwaAgenta: (a) => a, kluczDnia, poufnySzkic: () => false, MenuKomend: 0, Leniwy: 0, Przycisk: 0, Ikona: 0 });
    const Kompozytor = vm.runInContext(zrodloStartu("33-kompozytor.js") + "\n;Kompozytor", ctx);
    const uruchom = (x) => { x.sprzatnij?.(); x.sprzatnij = x.f(); x.nowy = false; };
    // efekty jak w Reacie: najpierw układ, potem reszta, a po zmianie stanu następne narysowanie
    const rysuj = () => {
      do {
        brudny = false; i = e = 0;
        Kompozytor({ watek: "w1", koordynator: "s:kernel", staly: true });
        for (const uklad of [true, false]) ef.filter((x) => x.uklad === uklad && x.nowy).forEach(uruchom);
      } while (brudny);
    };
    const schowaj = () => ef.forEach((x) => { x.sprzatnij?.(); x.sprzatnij = undefined; });
    const pokaz = () => { ef.forEach((x) => { x.nowy = true; }); for (const u of [true, false]) ef.filter((x) => x.uklad === u).forEach(uruchom); rysuj(); };
    const minelo = () => { for (const [n, [f, ms]] of [...zegary]) if (ms === 400) { zegary.delete(n); f(); } };
    rysuj();
    pole.onInput({ target: { value: "moje pytanie", selectionStart: 12 } });
    rysuj();
    schowaj();
    pokaz();
    assert.strictEqual(pole.value, "moje pytanie");
    minelo();
    schowaj();
    wywolaj(vm.runInContext(zrodloStartu(zrodlo) + `\n;${nazwa}`, ctx));
    pokaz();
    minelo();
    assert.match(pole.value, wzor);
    assert.ok(pole.value.endsWith("moje pytanie"));
    assert.strictEqual(lokalny.stan().szkice.w1.tekst, pole.value);
  }
  T.wymus = null;
});

test("powrót do długiej rozmowy składa tylko ekran, przewijanie odkrywa całość i nie gubi granicy nowych", () => {
  const historia = Array.from({ length: 80 }, (_, i) => p(`m${i}`, { tekst: "Raport. ".repeat(1000) }));
  const od = Os.poczatekOkna(historia, historia.length);
  assert.deepStrictEqual(historia.slice(od).map((x) => x.id), ["m79"]);
  const granica = Os.noweOdTad(historia, 17);
  const pierwsza = Os.poczatekOkna(historia, historia.length, granica);
  assert.ok(pierwsza < historia.findIndex((x) => x.id === granica));
});
test("okna osi: pierwszy ekran, zapas i pilne porcje aż do początku bez powtórek", () => {
  const krotkie = Array.from({ length: 81 }, (_, i) => p(`w${i}`, { tekst: "tak" }));
  const dluzsze = krotkie.map(x => ({ ...x, tekst: "a".repeat(900) }));
  assert.strictEqual(Os.poczatekOkna(dluzsze, 81), 79);
  assert.strictEqual(Os.poczatekOkna(dluzsze, 81, null, "pilne"), 73);
  const widoczne = [];
  for (let i = krotkie.length, n = 0; i; n++) {
    const tryb = n === 0 ? undefined : n % 2 ? "pilne" : "zapas";
    const j = Os.poczatekOkna(krotkie, i, null, tryb);
    assert.strictEqual(j, Math.max(0, i - (n === 0 ? 8 : n % 2 ? 24 : 4)));
    widoczne.unshift(...krotkie.slice(j, i));
    i = j;
  }
  assert.deepStrictEqual(widoczne, krotkie);
});
test("Przyrost w czasie przewijania: powtórka nie odświeża osi, inna treść dochodzi, kompresja wymienia oba kursory", () => {
  const os = { pozycje: [p("a", { kroki: [{ verb: "czytam" }] })], laduje: true, po: "k", przed: "b" };
  const odp = { pozycje: JSON.parse(JSON.stringify(os.pozycje)), po: "k" };
  assert.strictEqual(Os.osStrona(os, odp, "po"), os);
  odp.pozycje[0].kroki[0].verb = "piszę";
  const nowa = Os.osStrona(os, odp, "po");
  assert.strictEqual(nowa.pozycje[0].kroki[0].verb, "piszę");
  assert.strictEqual(nowa.laduje, true);
  const pelna = Os.osStrona(nowa, { ...odp, pelny: true, przed: "b2", po: "k2" }, "po");
  eq([pelna.przed, pelna.po, pelna.laduje], ["b2", "k2", false]);
});

// ------------------------------------------------------------------------------------------------ przebiegi

// ------------------------------------------------------------------------------------------------ widok osi
const PODAGENTY = modulyPodagentow();
test("Jarvo: pięć zadań, dopiski, pytanie, wznowienie i powrót do wątku nie rozdzielają zespołu", () => {
  const zlecenie = (n, pid = "r1") => ({ id: `${pid}:${n}`, rodzaj: "przekazanie", agent: "jarvo", przebieg_id: pid,
    karta: { task_id: `t${n}`, tytul: `Cel ${n}`, agent: "jarvo" } });
  const wpis = (id) => ({ id, rodzaj: "wlasciciel", tekst: id });
  const os = Os.osStrona(null, { pozycje: [wpis("start"), zlecenie(1), zlecenie(2), wpis("dopisek1"),
    zlecenie(3), wpis("dopisek2"), zlecenie(4), zlecenie(5)] });
  const pokaz = (o) => {
    const v = Os.widok(o.pozycje, []);
    eq(v.map((x) => x.rodzaj === "zespol" ? "zespół" : x.id), ["start", "zespół", "dopisek1", "dopisek2"]);
    return v[1];
  };
  const grupa = pokaz(os);
  eq(grupa.karty.map((x) => x.karta.task_id), ["t1", "t2", "t3", "t4", "t5"]);
  const { zadaniaZespolu, naglowekZadan } = PODAGENTY;
  const karty = Object.fromEntries(grupa.karty.map(({ karta }) => [karta.task_id, { ...karta, etap: "pracuje", od: 100 }]));
  karty.t2 = { ...karty.t2, etap: "zablokowana", pytanie: 17, powod: "Który wariant?", ostatnio: 180, czeka_od: 120, czas_pracy: 20 };
  karty.t4 = { ...karty.t4, etap: "gotowe", koniec: 135, podsumowanie: "Sprawdzono cztery warianty." };
  const lista = (g) => zadaniaZespolu(g, karty, []);
  const naglowki = (g, pl, en) => {
    for (const [j, t] of [["pl", pl], ["en", en]]) {
      PODAGENTY.T.wymus = j;
      assert.strictEqual(naglowekZadan(lista(g)), t);
    }
    PODAGENTY.T.wymus = "pl";
  };
  naglowki(grupa, "5 zadań: 3 w toku, 1 gotowe, 1 zablokowane", "5 tasks: 3 in progress, 1 done, 1 blocked");
  eq(lista(grupa).map((p) => p.id), ["t1", "t2", "t3", "t4", "t5"]);
  assert.strictEqual(lista(grupa)[3].teraz, "Sprawdzono cztery warianty.");
  assert.strictEqual(lista(grupa)[1].teraz, "Który wariant?");
  const po = Os.osStrona(os, { pozycje: [zlecenie(2, "wznowienie")] }, "po");
  karty.t2 = { ...karty.t2, etap: "pracuje", pytanie: null, czeka_od: null, proby: 2 };
  naglowki(pokaz(po), "5 zadań: 4 w toku, 1 gotowe", "5 tasks: 4 in progress, 1 done");
  assert.strictEqual(lista(pokaz(po))[1].teraz, "");
  const konce = [4, 5, 1, 3, 2].map((n) => {
    karty[`t${n}`] = { ...karty[`t${n}`], etap: "gotowe", koniec: 150 + n };
    return { id: `b${n}`, rodzaj: "budzenie", budzenie: { task_id: `t${n}`, status: "completed", wynik: `Wynik ${n}` } };
  });
  const koniec = Os.osStrona(po, { pozycje: konce }, "po");
  const inny = Os.osStrona(null, { pozycje: [zlecenie(9)] });
  eq(Os.widok(inny.pozycje, [])[0].karty.map((x) => x.karta.task_id), ["t9"]);
  for (const o of [koniec, Os.osStrona(inny, JSON.parse(JSON.stringify(koniec)))]) {
    const g = pokaz(o);
    eq(lista(g).map((p) => p.id), ["t1", "t2", "t3", "t4", "t5"]);
    assert.strictEqual(lista(g)[1].teraz, "Wynik 2");
    naglowki(g, "5 zadań: 5 gotowych", "5 tasks: 5 done");
  }
});

ASYNC_AKT.push(async () => {
  const ids = Array.from({ length: 81 }, (_, i) => `t_${String(i + 1).padStart(4, "0")}`);
  let stan = { karty: {} }, ponow, przerwij;
  const paczki = [];
  const ctx = vm.createContext({
    useEffect: (f) => f(), document: { visibilityState: "visible", addEventListener() {} },
    Strumien: { naZdarzenie() {} }, setTimeout: (f) => { ponow = f; }, clearTimeout() {},
    sklep: { stan: () => stan, ustaw: (f) => { stan = f(stan); } },
    api: { karty: { stan: (p) => {
      paczki.push(p.length);
      if (p[0] === ids[40] && paczki.length === 2) return new Promise((_, odrzuc) => { przerwij = odrzuc; });
      if (p[0] === ids[40] && paczki.length === 5) throw Error("offline");
      return { karty: Object.fromEntries(p.slice(0, 40).map((id) => [id, { etap: "gotowe", podsumowanie: id }])) };
    } } },
  });
  const useKartyWatku = vm.runInContext(fs.readFileSync(path.join(SRC, "35-karty.js"), "utf8") + "\n;useKartyWatku", ctx);
  useKartyWatku("w1", ids);
  await new Promise(setImmediate);
  eq(paczki, [40, 40, 1]);
  eq([0, 80].map((i) => stan.karty[ids[i]]?.podsumowanie), [ids[0], ids[80]]);
  przerwij(Error("503"));
  await new Promise(setImmediate);
  await ponow();
  assert.ok(!stan.karty[ids[40]], "błąd paczki nie znaczy, że karta zniknęła");
  await ponow();
  eq(ids.map((id) => stan.karty[id].podsumowanie), ids);
});

test("Zespół: brak odpowiedzi tablicy i oczekiwanie na start nie oznaczają pracy", () => {
  const P = PODAGENTY;
  const grupa = { karty: ["a", "b", "c"].map((task_id) => ({ karta: { task_id, agent: "jarvo", tytul: "Raport" } })) };
  const karty = { a: { etap: "gotowe" }, b: { etap: "czeka" } };
  try {
    for (const [j, tekst] of [["pl", "3 zadania: 1 w kolejce, 1 gotowe, sprawdzam stan (1)"],
      ["en", "3 tasks: 1 queued, 1 done, checking status (1)"]]) {
      P.T.wymus = j;
      const lista = P.zadaniaZespolu(grupa, karty, []);
      assert.strictEqual(P.naglowekZadan(lista), tekst);
      assert.ok(!lista.some((p) => p.stan === "pracuje"));
      const po = P.zadaniaZespolu(grupa, { ...karty, c: { etap: "gotowe" } }, []);
      assert.strictEqual(P.naglowekZadan(po), j === "pl" ? "3 zadania: 1 w kolejce, 2 gotowe" : "3 tasks: 1 queued, 2 done");
    }
  } finally { P.T.wymus = null; }
});

// 27.12 właściciel: blok „1 w toku, 1 gotowe” był cały czerwony i wyglądał jak awaria
test("Zespół: kolor bloku to kolor stanu z listy rozmówców, a czerwień tylko przy błędzie", () => {
  const P = PODAGENTY, css = zrodloStartu(path.join("..", "style.css"));
  const zadania = (...etapy) => P.zadaniaZespolu({ karty: etapy.map((e, i) => ({ karta: { task_id: `t${i}`, agent: "jarvo" } })) },
    Object.fromEntries(etapy.map((e, i) => [`t${i}`, { etap: e, pytanie: e === "zablokowana" ? 7 : undefined }])), []);
  const klasa = (...etapy) => P.klasaZadan(zadania(...etapy));
  eq([klasa("gotowe", "pracuje"), klasa("gotowe", "czeka"), klasa("gotowe", "gotowe"), klasa("porzucona", "gotowe")],
    ["is-w_tle", "is-kolejka", "is-gotowe", "is-blad"]);
  eq([klasa("pracuje", "zablokowana"), klasa("pracuje", "porzucona", "zablokowana")], ["is-blokada", "is-blad"]);
  eq(zadania("gotowe", "pracuje").map((p) => P.klasaZadania(p.stan)), ["is-gotowe", "is-w_tle"]);
  const barwa = (k) => new RegExp(`\\.j-po\\.is-zadania(?:\\.|:is\\([^)]*\\.)${k}\\b[^{]*\\{ --po: var\\((--[\\w-]+)\\)`).exec(css)[1];
  const lista = (k) => new RegExp(`\\.j-st\\.${k} \\{ color: var\\((--[\\w-]+)\\)`).exec(css)[1];
  eq([barwa("is-w_tle"), barwa("is-gotowe")], [lista("is-kolejka"), lista("is-wolny")]);
  const czerwone = ["--j-praca", "--j-blad"];
  eq(["is-w_tle", "is-kolejka", "is-gotowe", "is-blokada", "is-blad"].filter((k) => czerwone.includes(barwa(k))), ["is-blad"]);
});

// 27.12 właściciel: pod zadaniem w toku stało surowe polecenie powłoki
test("Zadanie w toku mówi zdaniem, co agent robi, a polecenia i kodu nie pokazuje", () => {
  const P = PODAGENTY;
  const teraz = (t) => P.zadaniaZespolu({ karty: [{ karta: { task_id: "a", agent: "jarvo" } }] }, { a: { etap: "pracuje", teraz: t } }, [])[0].teraz;
  const krok = (ikona, verb, verb_en, detail = "") => ({ ikona, verb, verb_en, detail });
  const przypadki = [
    [krok("terminal", "terminal", "terminal", "cd /home/x/M-261227-reddit-local-ai/udzial && ls -la && ls out 2>/dev/null; date; which agyr; j…"), "pracuje w terminalu", "working in the terminal"],
    [krok("terminal", "liczy w Pythonie", "running Python", "import re"), "liczy w Pythonie", "running Python"],
    [krok("browser", "w przeglądarce", "in browser", "const t = await page.title(); return t"), "w przeglądarce", "in browser"],
    [krok("browser", "w przeglądarce", "in browser", "Szukam ceny"), "w przeglądarce Szukam ceny", "in browser Szukam ceny"],
    [krok("search", "szuka", "searching", "lokalne AI (Reddit)"), "szuka lokalne AI (Reddit)", "searching lokalne AI (Reddit)"],
    [krok("page", "czyta stronę", "reading page", "https://x.pl/a?b=f(1);c"), "czyta stronę https://x.pl/a?b=f(1);c", "reading page https://x.pl/a?b=f(1);c"],
    [krok("file", "czyta", "reading", "/home/x/udzial/out/WYNIK.md"), "czyta …/out/WYNIK.md", "reading …/out/WYNIK.md"],
    [{ tekst: "**Sprawdzam** `reguły`" }, "Sprawdzam reguły", "Sprawdzam reguły"],
  ];
  try {
    for (const [t, pl, en] of przypadki) for (const [j, zdanie] of [["pl", pl], ["en", en]]) {
      P.T.wymus = j;
      assert.strictEqual(teraz(t), zdanie);
    }
  } finally { P.T.wymus = null; }
});

test("Zespół PL i EN: wynik z osi zostaje w grupie i rozwiniętej karcie bez stanu z tablicy", () => {
  const karta = { task_id: "t_0041", agent: "jarvo-web" };
  const [g] = Os.widok([{ id: "p", rodzaj: "przekazanie", agent: "jarvo", przebieg_id: "r", karta, tekst: "Audyt SEO" },
    { id: "b", rodzaj: "budzenie", budzenie: { task_id: karta.task_id, status: "completed", wynik: "Logo 41" } }], []);
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  const ctx = vm.createContext({
    T, html: htm.bind((typ, props, ...dzieci) => ({ typ, props, dzieci })), useSklep: (f) => f({ karty }),
    useState: (v) => [v], useRef: () => ({}), useEffect() {}, useAgent() {}, useIdJarvo() {}, useTelefon() {}, useTeraz: () => 10,
    cx: () => "", nazwaAgenta: (a) => a, Awatar: "avatar", Ikona: "icon", TrescMd: "md", fileFromPath: (p) => p,
  });
  const karty = {};
  const KartaPracy = vm.runInContext(fs.readFileSync(path.join(SRC, "35-karty.js"), "utf8") + "\n;KartaPracy", ctx);
  const wynik = (x) => x?.typ === "md" ? x.props.tekst : typeof x?.typ === "function" ? wynik(x.typ(x.props))
    : x?.dzieci?.flat(Infinity).map(wynik).find(Boolean);
  for (const j of ["pl", "en"]) {
    T.wymus = PODAGENTY.T.wymus = j;
    for (const k of [null, { etap: "porzucona", niedostepna: true }, { etap: "gotowe" }]) {
      karty.t_0041 = k;
      const [p] = PODAGENTY.zadaniaZespolu(g, karty, []);
      eq([p.stan, p.teraz, p.etap, p.opis], ["gotowe", "Logo 41", T("karta.e_gotowe"), "Audyt SEO"]);
      const widok = KartaPracy({ x: p.x });
      assert.strictEqual(widok.props["aria-label"], "jarvo-web: Audyt SEO");
      assert.strictEqual(wynik(widok), "Logo 41");
    }
    const [wznowione] = PODAGENTY.zadaniaZespolu(g, { t_0041: { etap: "pracuje" } }, []);
    assert.strictEqual(wznowione.stan, "pracuje");
    // karta z tablicy bez etapu i bez tytułu: etap domyślny zostaje, tytuł z przekazania
    karty.t_0099 = { task_id: "t_0099", etap: null };
    const bezEtapu = KartaPracy({ x: { karta: { task_id: "t_0099", agent: "jarvo-web" }, tekst: "Audyt SEO" } });
    assert.strictEqual(bezEtapu.props["data-etap"], "czeka");
    assert.strictEqual(bezEtapu.props["aria-label"], "jarvo-web: Audyt SEO");
    karty.t_0099 = { task_id: "t_0099", agent: "jarvo-web", tytul: "Audyt SEO", etap: null };
    assert.strictEqual(KartaPracy({ x: { karta: { task_id: "t_0099" } } }).props["data-etap"], "czeka");
  }
  T.wymus = PODAGENTY.T.wymus = null;
});

function komunikatyTury() {
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  const ponowione = [];
  const widok = vm.runInNewContext(zrodloStartu("32-wiadomosc.js") + "\n;({ MetaPrzebiegu, BladTury, BladPrzebiegu })", {
    Os, T, isPL: () => T.wymus === "pl", nazwaAgenta: (a) => a, React: { memo: (f) => f }, Przycisk: "button", Ikona: "icon",
    html: htm.bind((typ, props, ...dzieci) => ({ typ, props, dzieci })), akcje: { ponow: (id) => ponowione.push(id) },
  });
  const drzewo = (x) => (Array.isArray(x) ? x.flatMap(drzewo) : x?.typ ? [x, ...x.dzieci.flatMap(drzewo)] : [x]);
  return { ...widok, drzewo, ponowione };
}
test("Zatrzymane i restart: tylko ostatnia tura agenta ma Ponów, także na żywo", () => {
  const { MetaPrzebiegu, BladPrzebiegu, drzewo } = komunikatyTury();
  const przyciski = (x) => drzewo(x).filter((v) => v?.typ === "button").map((g) => g.dzieci.join("").trim());
  const stop = { id: "p1", agent: "jarvo", rola: "rozmowa", stan: "zatrzymane", utworzony_at: 1, mozna_ponowic: true };
  const nowsza = { ...stop, id: "p2", stan: "gotowe", utworzony_at: 2 };
  const restart = { ...stop, stan: "przerwane", blad: { kod: "przerwana_restartem", komunikat: "Przerwane", komunikat_en: "Interrupted" } };
  const zywy = (p, q) => Os.widok([], [p, q]).find((x) => x.przebieg?.id === p.id).przebieg;
  try {
    for (const [lang, napis, stan] of [["pl", "Ponów", "Zatrzymane"], ["en", "Retry", "Stopped"]]) {
      T.wymus = lang;
      for (const mozna_ponowic of [false, true]) {
        const meta = MetaPrzebiegu({ p: { ...stop, mozna_ponowic } });
        assert.ok(drzewo(meta).includes(stan));
        eq(przyciski(meta), mozna_ponowic ? [napis] : []);
        eq(przyciski(BladPrzebiegu({ p: { ...restart, mozna_ponowic } })), mozna_ponowic ? [napis] : []);
      }
      const czesc = { rodzaj: "agent", id: "a1", przebieg_id: "dopisek", przebiegi: ["p1", "dopisek"], tekst: "391" };
      const [odp] = Os.widok([czesc], [stop, nowsza]);
      assert.strictEqual(odp.zatrzymany?.id, stop.id);
      const etykieta = MetaPrzebiegu({ p: odp.zatrzymany });
      assert.ok(drzewo(etykieta).includes(stan));
      eq(przyciski(etykieta), []);
      eq(przyciski(MetaPrzebiegu({ p: zywy(stop, nowsza) })), []);
      eq(przyciski(BladPrzebiegu({ p: zywy(restart, nowsza) })), []);
      for (const kod of ["klucz", "model", "limit_modelu", "brama_niedostepna", "zgubione"]) {
        const blad = { kod, komunikat: "Próba nieudana", komunikat_en: "Attempt failed" };
        const p = zywy({ ...stop, stan: kod === "zgubione" ? kod : "blad", mozna_ponowic: undefined, blad }, nowsza);
        const karta = BladPrzebiegu({ p });
        assert.ok(przyciski(karta).includes(napis), kod);
        assert.ok(drzewo(karta).includes(lang === "pl" ? blad.komunikat : blad.komunikat_en), kod);
      }
      for (const q of [{ stan: "wlaczony" }, { stan: "anulowane", ponowienie_z: stop.id }, { stan: "dopisany", dopisany_do: stop.id }]) {
        eq(przyciski(MetaPrzebiegu({ p: zywy(stop, { ...nowsza, ...q }) })), [napis]);
        eq(przyciski(BladPrzebiegu({ p: zywy(restart, { ...nowsza, ...q }) })), [napis]);
      }
      eq(przyciski(MetaPrzebiegu({ p: zywy(stop, { ...nowsza, agent: "inny" }) })), [napis]);
    }
  } finally { T.wymus = null; }
});

test("Przerwanie i zgubienie bez kodu: po następnej turze zostaje opis bez Ponów", () => {
  const { BladPrzebiegu, BladTury, drzewo } = komunikatyTury();
  const druga = { id: "p2", stan: "gotowe", agent: "jarvo", rola: "rozmowa", utworzony_at: 2 };
  try {
    for (const jezyk of ["pl", "en"]) {
      T.wymus = jezyk;
      for (const stan of ["przerwane", "zgubione"]) {
        const tura = { ...druga, id: "p1", stan, utworzony_at: 1, mozna_ponowic: true, blad: null };
        const czesc = { id: "a1", rodzaj: "agent", przebieg_id: "p1", tekst: "391" };
        const blad = { ...tura, id: "b1", rodzaj: "blad_tury", przebieg_id: "p1" };
        for (const poz of [[], [czesc], [blad], [czesc, blad]]) for (const ostatnia of [false, true]) {
          const lista = ostatnia ? [tura] : [tura, druga];
          const bledy = Os.widok(poz, lista).filter((x) => x.rodzaj === "blad_tury" || x.przebieg);
          assert.strictEqual(bledy.length, 1, stan);
          const [x] = bledy;
          const d = drzewo(x.przebieg ? BladPrzebiegu({ p: x.przebieg }) : BladTury({ x }));
          eq(d.filter((v) => v?.typ === "button").map((g) => g.dzieci.join("").trim()), ostatnia ? [T("przebieg.ponow")] : []);
          const tekst = T(`przebieg.${stan}`);
          assert.ok(d.includes(ostatnia ? tekst : tekst.split(",")[0]));
        }
      }
    }
  } finally { T.wymus = null; }
});

test("Tura przerwana restartem mówi to i ma Ponów także z osi po odświeżeniu, bez rady o modelu", () => {
  const { BladTury, drzewo, ponowione } = komunikatyTury();
  const blad = { kod: "przerwana_restartem", komunikat: "Restart Jarva przerwał tę pracę.", komunikat_en: "A Jarvo restart interrupted this work." };
  const rysuj = (b, mozna_ponowic = false) => {
    const d = drzewo(BladTury({ x: { rodzaj: "blad_tury", przebieg_id: "p1", agent: "jarvo", tekst: "x", blad: b, mozna_ponowic } }));
    return { teksty: d.filter((v) => typeof v === "string").map((v) => v.trim()), przyciski: d.filter((v) => v?.typ === "button") };
  };
  try {
    for (const [lang, zdanie, napis] of [["pl", blad.komunikat, "Ponów"], ["en", blad.komunikat_en, "Retry"]]) {
      T.wymus = lang;
      const w = rysuj(blad, true);
      assert.ok(w.teksty.includes(zdanie));
      eq(w.przyciski.map((g) => g.dzieci.join("").trim()), [napis]);
      w.przyciski[0].props.onClick();
      assert.strictEqual(ponowione.pop(), "p1");
      eq(rysuj(blad).przyciski, []);
      eq(rysuj(undefined).przyciski.map((g) => g.dzieci.join("").trim()), [T("blad.otworz_model")]);
    }
  } finally { T.wymus = null; }
});

test("Kompresja, dopisek i czas tury: wynik nie wraca do oczekiwania, kolejka znika po dostarczeniu", () => {
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  const kod = ["32-wiadomosc.js", "33-komendy.js", "33-kompozytor.js"].map((p) => fs.readFileSync(path.join(SRC, p), "utf8")).join("\n");
  const tura = { id: "p", watek_id: "w", agent: "Kernel", stan: "pracuje", przyjety_at: 100,
    kroki: [{ ts: 120, narzedzie: "read", czas_ms: 20 }, { ts: 4753, narzedzie: "bash", verb: "terminal" }] };
  const q = { id: "q", wpis_id: "e", watek_id: "w", agent: "Kernel", stan: "przyjety", powod: "kolejka" };
  const s = { przebiegi: { p: tura, q } };
  const widok = vm.runInNewContext(kod + "\n;({ PasekNaZywo, LiniaKolejki, ZaPraca, czekajacyWpisu, KomendaWToku, KartaKomendy, Komendy })", {
    Os, T, Czas, Pisanie, plytko, Date: { now: () => 4754000 }, isPL: () => T.wymus === "pl", nazwaAgenta: (a) => a,
    html: htm.bind((typ, props, ...dzieci) => ({ typ, props, dzieci })), React: { memo: (f) => f }, cx: (...a) => a.join(" "),
    useSklep: (f) => f(s), useState: (v) => [typeof v === "function" ? v() : v, () => {}], useEffect() {},
    NaZywo: { ostatnie: () => null, ostatnieWatku: () => null }, sklep: { stan: () => s },
    PrzyciskNaZywo: "live", Przycisk: "button", Ikona: "icon", TrescMd: "md",
  });
  const drzewo = (x) => x?.typ ? [x, ...x.dzieci.flatMap(drzewo)] : [x];
  const tekst = (x) => drzewo(x).filter((v) => typeof v === "string").join("");
  const wpis = { id: "cmd", rodzaj: "system", utworzony_at: 4750, dane: { typ: "komenda", komenda: "compact", trwa: true } };
  const wynik = { ...wpis, dane: { typ: "komenda", komenda: "compact", kompresja: { przed: 90000, po: 10000, procent: 10, czas: 4752 } } };
  const os = Os.osWpis(Os.osWpis({ pozycje: [] }, wpis), wynik);
  assert.strictEqual(Os.osWpis(os, wpis), os);
  const komp = (ts) => ({ id: `s${ts}`, rodzaj: "kompresja", ts });
  eq(Os.widok([...os.pozycje, komp(4752), komp(4762)], []).map((p) => p.id), ["cmd", "s4762"]);
  try {
    for (const lang of ["pl", "en"]) {
      T.wymus = lang;
      const pl = lang === "pl", czas = pl ? "tura 1:17:34" : "turn 1:17:34";
      s.przebiegi = { p: tura, q };
      const pasek = tekst(widok.PasekNaZywo({ przebiegi: [q, tura], watek: "w" }));
      assert.ok(pasek.includes(czas) && pasek.includes(pl ? "w kolejce: 1" : "queued: 1"), pasek);
      const p = widok.czekajacyWpisu(s.przebiegi, "e");
      assert.ok(tekst(widok.LiniaKolejki({ p })).includes(pl ? "Czeka w kolejce" : "Waiting in the queue"));
      assert.ok(tekst(widok.ZaPraca({ p })).includes(czas));
      s.przebiegi = { p: tura, q: { ...q, stan: "wlaczony" } };
      assert.strictEqual(widok.czekajacyWpisu(s.przebiegi, "e"), null);
      const wiersz = (d) => widok.KomendaWToku({ x: os.pozycje[0], d });
      assert.ok(drzewo(wiersz(wpis.dane)).some((x) => x?.props?.class === "j-spin"));
      const gotowe = wiersz(wynik.dane);
      assert.ok(!drzewo(gotowe).some((x) => x?.props?.class === "j-spin"));
      assert.ok(tekst(gotowe).includes("→"));
    }
  } finally { T.wymus = null; }
});

test("Os.widok: prośba o zgodę zostaje osobną wiadomością z przyciskami, gdy agent w tej samej turze pisze dalej", () => {
  const p = (id, ts, reszta) => ({ id, ts, rodzaj: "agent", agent: "jarvo", przebieg_id: "r1", ...reszta });
  for (const [prosba, przed, po] of [
    ["Kupuję. [[zgoda-platnosc: 49 zł | sklep.pl]]", "Sprawdzam cenę.", "Czekam na Twoją decyzję."],
    ["Buying. [[zgoda-platnosc: 49 USD | shop.com]]", "Checking the price.", "Waiting for your decision."],
    ["Taki mam plan. [[czeka-na-tak]]", "Sprawdzam.", "Czekam."], ["Here is the plan. [[czeka-na-tak]]", "Checking.", "Waiting."],
  ]) {
    const w = Os.widok([p("m0", 1, { tekst: przed }), p("m1", 2, { tekst: prosba }),
      p("k1", 3, { rodzaj: "kroki", kroki: [{ ts: 3, narzedzie: "bash" }] }), p("m2", 4, { tekst: po })], []);
    eq(w.filter((x) => x.rodzaj === "agent").map((x) => [x.id, x.tekst]), [["m0", przed], ["m1", prosba], ["m2", po]]);
  }
});

test("Os.widok: odpowiedź na dopisek wysłany osobno nie zastępuje zatrzymanej tury", () => {
  const stop = { id: "p1", wpis_id: "m1", agent: "jarvo", stan: "zatrzymane", tekst: "" };
  const dopisek = { id: "q", wpis_id: "m2", agent: "jarvo", stan: "gotowe" };
  const wpisy = [p("m1", { rodzaj: "wlasciciel" }), p("m2", { rodzaj: "wlasciciel", wpis: { dane: { dopisane_do: "p1" } } })];
  const blad = p("t1", { rodzaj: "blad_tury", przebieg_id: "p1", zatrzymany: stop });
  const odpowiedz = p("aq", { rodzaj: "agent", agent: "jarvo", przebieg_id: "q", tekst: "391" });
  const czesc = p("a1", { rodzaj: "agent", agent: "jarvo", przebieg_id: "p1", tekst: "Zaczynam" });
  const widok = (pozycje, przebiegi) => Os.widok(pozycje, przebiegi).map((x) => [x.id, (x.zatrzymany || x.przebieg)?.id || null]);
  eq(widok([...wpisy, odpowiedz], [stop, dopisek]), [["m1", null], ["m2", null], ["z:p1", "p1"], ["aq", null]]);
  eq([widok([...wpisy, blad, odpowiedz], [stop, dopisek]), widok([...wpisy, czesc, blad, odpowiedz], [])], [
    [["m1", null], ["m2", null], ["z:p1", "p1"], ["aq", null]],
    [["m1", null], ["m2", null], ["a1", "p1"], ["aq", null]],
  ]);
});
// Plan 323, nr 7: zatrzymana tura po następnej wiadomości i odświeżeniu pokazywała się jako urwana odpowiedź
for (const jezyk of ["pl", "en"]) ASYNC_AKT.push(async () => {
  const stop = { id: "p1", watek_id: "w1", wpis_id: "m1", agent: "jarvo", stan: "zatrzymane", utworzony_at: 1, zakonczony_at: 2 };
  const strona = { pozycje: [p("m1", { rodzaj: "wlasciciel", ts: 1 }),
    p("t1", { rodzaj: "blad_tury", agent: "jarvo", przebieg_id: "p1", ts: 2, zatrzymany: stop })] };
  const dalej = [p("m2", { rodzaj: "wlasciciel", ts: 3 }), p("a2", { agent: "jarvo", przebieg_id: "p2", ts: 4 })];
  const nowsza = { pozycje: dalej, przed: "k1", po: "k2" }, calosc = { ...strona, pozycje: [...strona.pozycje, ...dalej], po: "k2" };
  const stan = async (strony, droga, szosty) => {
    const ctx = vm.createContext({ setTimeout, clearTimeout, localStorage: { getItem: () => null, setItem() {}, removeItem() {} }, isPL: () => jezyk === "pl", T: (k) => SLOWNIK[jezyk][k],
      window: { addEventListener() {} }, document: { addEventListener() {} }, React: {}, Strumien: { migawka: async (_, pobierz, wgraj) => wgraj(await pobierz()), slucha: () => true, slychac: () => true },
      api: { przebiegi: { ponow: async () => ({ przebieg: { id: "p3", watek_id: "w1", stan: "gotowe", ponowienie_z: "p1" } }) },
        rozmowy: { wez: async () => ({ watek: { id: "w1", przebiegi_do_ponowienia: [] } }), os: async () => {
          // serwer przy każdej stronie mówi, które tury ponowiono i które można jeszcze ponowić
          const o = strony.shift(), tury = [...(o.zatrzymane || []), ...o.pozycje.map((x) => ({ ...x, ...x.zatrzymany, id: x.przebieg_id })), szosty || {}];
          return { ponowione: [], do_ponowienia: tury.filter((q) => q.mozna_ponowic).map((q) => q.id), ...o };
        } } } });
    if (szosty) {
      const piec = Array.from({ length: 5 }, (_, i) => ({ ...stop, id: `q${i}`, agent: `agent${i}`, mozna_ponowic: true }));
      ctx.api.rozmowy.wez = async () => ({ watek: { id: "w1", przebiegi_do_ponowienia: piec } });
      ctx.api.przebiegi.wez = async (id) => ({ przebieg: id === szosty.id ? szosty : null });
    }
    const { sklep, akcje } = vm.runInContext(["02-sklep.js", "15-os.js", "16-akcje.js", "33-komendy.js"].map(zrodloStartu).join("\n") + "\n;({ sklep, akcje })", ctx);
    await droga(akcje, sklep);
    await new Promise((ok) => setTimeout(ok, 0));
    const s = sklep.stan();
    return Os.widok(s.os.w1.pozycje, Object.values(s.przebiegi)).map((x) => [x.id, x.przebieg?.stan || null]);
  };
  const poprawne = [["m1", null], ["z:p1", "zatrzymane"], ["m2", null], ["a2", null]];
  const restart = { ...stop, stan: "przerwane", mozna_ponowic: false, blad: { kod: "przerwana_restartem",
    komunikat: "Restart Jarva przerwał tę pracę.", komunikat_en: "A Jarvo restart interrupted this work." } };
  const bezWiersza = { pozycje: [strona.pozycje[0]], zatrzymane: [restart], po: "k1" };
  const poRestarcie = [["m1", null], ["z:p1", "przerwane"], ["m2", null], ["a2", null]];
  const poNastepnej = { ...bezWiersza, pozycje: [...bezWiersza.pozycje, ...dalej], po: "k2" };
  eq(await stan([poNastepnej], (a) => a.otworzWatek("w1")), poRestarcie);
  eq(await stan([bezWiersza, nowsza], async (a) => {
    await a.otworzWatek("w1");
    a.zapomnijWatek("w1");
    await a.otworzWatek("w1", true);
  }), poRestarcie);
  eq(await stan([nowsza, bezWiersza], async (a) => { await a.otworzWatek("w1"); await a.wczesniejsze("w1"); }), poRestarcie);
  eq(await stan([bezWiersza, { ...nowsza, ponowione: ["p1"] }], async (a) => {
    await a.otworzWatek("w1");
    a.dociagnijOs("w1");
  }), [poRestarcie[0], ...poRestarcie.slice(2)]);
  const czesc = p("a1", { rodzaj: "agent", agent: "jarvo", przebieg_id: "p1", tekst: "391", ts: 2 });
  const { BladTury, BladPrzebiegu, drzewo } = komunikatyTury();
  try {
    T.wymus = jezyk;
    for (const mozna_ponowic of [true, false]) {
      const tura = { ...restart, mozna_ponowic };
      const blad = { ...strona.pozycje[1], zatrzymany: null, blad: tura.blad, mozna_ponowic };
      for (const poz of [bezWiersza.pozycje, [czesc], [czesc, blad], [...bezWiersza.pozycje, blad]]) {
        const wynik = Os.widok(poz, [tura]);
        const bledy = wynik.filter((x) => x.rodzaj === "blad_tury" || x.przebieg?.blad);
        assert.strictEqual(bledy.length, 1, jezyk);
        const [x] = bledy;
        const d = drzewo(x.przebieg ? BladPrzebiegu({ p: x.przebieg }) : BladTury({ x }));
        assert.ok(d.includes(mozna_ponowic ? (jezyk === "pl" ? tura.blad.komunikat : tura.blad.komunikat_en) : T("przebieg.restart_bez_ponowienia")));
        eq(d.filter((v) => v?.typ === "button").map((g) => g.dzieci.join("").trim()), mozna_ponowic ? [T("przebieg.ponow")] : []);
      }
    }
  } finally { T.wymus = null; }
  const powrot = (ponow) => async (a, sklep) => {
    await a.otworzWatek("w1");
    sklep.ustaw((s) => Os.zastosujZdarzenie(s, "przebieg.stan", { przebieg: stop }));
    if (ponow) await a.ponow("p1");
    a.zapomnijWatek("w1");
    await a.otworzWatek("w1", true);
  };
  const przyrost = { po: "k2", pozycje: [] };
  const wyniki = await Promise.all([false, true].map((ponow) => stan([calosc, ponow ? { ...przyrost, ponowione: ["p1"] } : przyrost], powrot(ponow))));
  // Przy powrocie przyrost nie zawiera starej tury. Nowa migawka wątku nie daje jej już prawa do ponowienia.
  const poprzednia = { ...stop, mozna_ponowic: true };
  // Przy wyjściu ponowienie jeszcze czekało w kolejce. Po anulowaniu pierwotna tura nadal jest ostatnia,
  // choć w migawce wątku pięć nowszych prac innych agentów zajmuje całą listę.
  for (const koniec of ["przerwane", "zgubione"]) {
    const tura = { ...poprzednia, stan: koniec, rola: "rozmowa" };
    await stan([{ ...bezWiersza, zatrzymane: [tura] }, przyrost], async (a, sklep) => {
      await a.otworzWatek("w1");
      const zmien = (q) => sklep.ustaw((s) => Os.zastosujZdarzenie(s, "przebieg.stan", { przebieg: q }));
      zmien({ ...tura, id: "dopisek", stan: "wlaczony", utworzony_at: 2, mozna_ponowic: false });
      const q = { id: "q", watek_id: "w1", agent: "jarvo", rola: "rozmowa", ponowienie_z: tura.id, utworzony_at: 3 };
      zmien({ ...q, stan: "kolejka" });
      a.zapomnijWatek("w1");
      zmien({ ...q, stan: "anulowane" });
      await a.otworzWatek("w1", true);
      const s = sklep.stan();
      const p = Os.widok(s.os.w1.pozycje, Object.values(s.przebiegi)).find((x) => x.id === "z:p1")?.przebieg;
      assert.strictEqual(p?.mozna_ponowic, true, `${jezyk}: ${koniec}`);
    }, tura);
  }
  for (const os of [
    { ...strona, pozycje: [strona.pozycje[0], { ...strona.pozycje[1], zatrzymany: poprzednia }] },
    { pozycje: [strona.pozycje[0]], zatrzymane: [poprzednia] },
    { pozycje: [{ ...strona.pozycje[1], zatrzymany: null, mozna_ponowic: true, blad: { kod: "przerwana_restartem" } }] },
  ]) {
    for (const mozna_ponowic of [true, false]) {
      await stan([{ ...os, po: "k1" }, przyrost], async (a, sklep) => {
        await a.otworzWatek("w1");
        a.zapomnijWatek("w1");
        await a.otworzWatek("w1", true);
        const s = sklep.stan();
        const x = Os.widok(s.os.w1.pozycje, Object.values(s.przebiegi)).find((x) => x.id === "z:p1" || x.id === "t1");
        assert.strictEqual((x.przebieg || x).mozna_ponowic, mozna_ponowic, jezyk);
      }, { ...stop, mozna_ponowic });
    }
    for (const powrot of [true, false]) {
      const nowa = { po: "k2", pozycje: [dalej[1]], ponowione: ["p1"] };
      const widoczne = await stan([{ ...os, po: "k1" }, nowa], async (a) => {
        await a.otworzWatek("w1");
        if (powrot) {
          a.zapomnijWatek("w1");
          await a.otworzWatek("w1", true);
        } else a.dociagnijOs("w1");
      });
      eq(widoczne.map(([id]) => id), os.pozycje[0].id === "m1" ? ["m1", "a2"] : ["a2"]);
    }
    await stan([{ ...os, po: "k1" }, { po: "k2", pozycje: dalej }], async (a, sklep) => {
      const moze = () => {
        const s = sklep.stan(), x = Os.widok(s.os.w1.pozycje, Object.values(s.przebiegi)).find((x) => x.id === "z:p1" || x.id === "t1");
        return (x.przebieg || x).mozna_ponowic;
      };
      await a.otworzWatek("w1");
      assert.strictEqual(moze(), true);
      a.zapomnijWatek("w1");
      await a.otworzWatek("w1", true);
      assert.strictEqual(moze(), false);
    });
  }
  eq(wyniki, [poprawne, [poprawne[0], ...poprawne.slice(2)]]);
  eq(await stan([{ ...calosc, pozycje: calosc.pozycje.slice(1) }], (a) => a.otworzWatek("w1")), poprawne.slice(1));
  const bezBledu = { pozycje: [strona.pozycje[0], ...dalej], zatrzymane: [stop], po: "k2" };
  eq(await stan([bezBledu, przyrost], powrot(false)), poprawne);
  for (const os of [calosc, bezBledu]) {
    eq(await stan([os, przyrost], async (a, sklep) => {
      await a.otworzWatek("w1");
      const q = { id: "q", watek_id: "w1", stan: "anulowane", ponowienie_z: stop.id };
      sklep.ustaw((s) => Os.zastosujZdarzenie(s, "przebieg.stan", { przebieg: q }));
      a.zapomnijWatek("w1");
      await a.otworzWatek("w1", true);
    }), poprawne);
  }
  eq(await stan([bezBledu], (a) => a.otworzWatek("w1")), poprawne);
  const poczatek = { pozycje: [strona.pozycje[0]], po: "k1" }, reszta = { pozycje: calosc.pozycje.slice(1), po: "k2" };
  eq(await stan([poczatek, reszta], async (a) => { await a.otworzWatek("w1"); await a.otworzWatek("w1", true); }), poprawne);
  eq(await stan([calosc], (a) => a.otworzWatek("w1")), poprawne);
  eq(await stan([nowsza, strona], async (a) => { await a.otworzWatek("w1"); await a.wczesniejsze("w1"); }), poprawne);
  eq(await stan([calosc], (a) => a.dociagnijOs("w1", true)), poprawne);
});
test("Os.KONCOWE: siedem stanów końcowych, a stan z paska pracy i z błędu ma tekst", () => {
  eq([...Os.KONCOWE].sort(), ["anulowane", "blad", "gotowe", "przerwane", "wlaczony", "zatrzymane", "zgubione"]);
  for (const st of [...Os.DO_ZATRZYMANIA, "blad", "przerwane", "zgubione", "zatrzymane"]) {
    assert.ok(SLOWNIK.pl[`przebieg.${st}`] && SLOWNIK.en[`przebieg.${st}`], st);
  }
});

const MD = (t) => JSON.parse(JSON.stringify(Md.parsuj(t)));
const wezly = (b, out = []) => {
  for (const x of b || []) { out.push(x); wezly(x.d, out); if (x.el) x.el.forEach((e) => wezly(e.d, out)); if (x.nag) x.nag.forEach((c) => wezly(c, out));
    if (x.wiersze) x.wiersze.forEach((w) => w.forEach((c) => wezly(c, out))); }
  return out;
};
const linki = (t) => wezly(MD(t)).filter((x) => x.t === "link" || x.t === "url" || x.t === "obraz").map((x) => x.href || x.src);
test("Md: link file:// z raportu modelu to nazwa z wierszami, a plik floty otwiera się jak ścieżka", () => {
  // 27.12: odpowiedź pomocnika miała 103 zapisy [plik.rs](file:///…#L20-L32) wypisane w całości
  const tekst = (t) => wezly(MD(t)).filter((x) => x.t === "tekst").map((x) => x.v).join("");
  eq(tekst("zob. [utrzymanie.rs](file:///home/jaro/praca/rust/utrzymanie.rs#L20-L32)."), "zob. utrzymanie.rs:20-32.");
  eq(tekst("[a.rs](file:///x/a.rs#L7) i [b.md](file:///x/b.md)"), "a.rs:7 i b.md");
  const flota = wezly(MD("[a.html](file:///opt/data/jarvo/workspaces/web/a.html#L3)"));
  assert.ok(flota.some((x) => x.t === "sciezka" && x.v === "/opt/data/jarvo/workspaces/web/a.html"));
  eq(linki("[x](file:///etc/passwd) [y](file://host/udzial/plik)"), []);
  eq(tekst("[y](file://host/udzial/plik)"), "[y](file://host/udzial/plik)");
  // adres pliku ma polskie litery zapisane procentami, a serwer dostaje zwykłą ścieżkę
  const zProcentami = wezly(MD("[r](file:///opt/data/jarvo/workspaces/web/raport-%C5%82%C3%B3d%C5%BA.md)"));
  assert.ok(zProcentami.some((x) => x.t === "sciezka" && x.v === "/opt/data/jarvo/workspaces/web/raport-łódź.md"));
  eq(tekst("[z](file:///x/zly%ZZzapis.md#L2)"), "z:2");
  // pusta etykieta: zostaje nazwa pliku, a nie samo „:20” albo nic
  eq(tekst("Wynik: [](file:///home/jan/raport%20ko%C5%84cowy.txt#L20) i [](file:///home/jan/b.txt)"), "Wynik: raport końcowy.txt:20 i b.txt");
  // to samo na dnie zagnieżdżenia wyróżnień, gdzie etykieta nie jest już rozbierana
  eq(tekst("**_~~[](file:///home/jan/b.txt#L2)~~_**"), "b.txt:2");
});

// rdzeń (41-na-zywo.js): urządzenie z kroku i przycisk; pakiet „podglad” (42-podglad.js): czyste funkcje okna
const NA_ZYWO = (() => {
  const ctx = vm.createContext({ Os, React: {}, html: (s, ...v) => ({ s: s.join("|"), v }), cx: (...x) => x.filter(Boolean).join(" "),
    T: (k, p) => (p ? `${k}:${JSON.stringify(p)}` : k), L: (pl) => pl, useState: (v) => [typeof v === "function" ? v() : v, () => {}],
    useEffect: () => {}, useRef: (v) => ({ current: v }), useSklep: () => null, Leniwy: () => null, Ikona: () => null, Zasoby: { daj(o) { ctx.Z = o; } },
    Czas: { trwanie: (s) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, "0")}` },
    Date, Math, JSON, Map, Set, Object, Array, Number, String, RegExp, isFinite, Uint8Array });
  vm.runInContext(fs.readFileSync(path.join(SRC, "41-na-zywo.js"), "utf8") + "\n;globalThis.M = { NaZywo, PrzyciskNaZywo, nazwaUrzadzenia, ikonaUrzadzenia };", ctx);
  vm.runInContext(fs.readFileSync(path.join(SRC, "42-podglad.js"), "utf8"), ctx);
  return { ...ctx.M, ...ctx.Z };
})();

test("Wróć do zadań: pasek tylko przy trwającym zadaniu poza widokiem, bez listy innych zleceń, skok do najnowszego", () => {
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  const karty = {}, skoki = [];
  const ctx = vm.createContext({ T, React: {}, SLOWNIK: { pl: {}, en: {} }, isPL: () => T.wymus !== "en", Zasoby: { daj() {} }, Os, Czas, nazwaAgenta: (a) => a,
    L: (pl, en) => (T.wymus === "en" ? en : pl), useSklep: (f) => f({ karty, przebiegi: {} }), useEffect() {}, cx: (...a) => a.filter(Boolean).join(" "), Ikona: "i",
    html: htm.bind((typ, props, ...dzieci) => ({ typ, props, dzieci })) });
  Object.assign(SLOWNIK.pl, PODAGENTY.SLOWNIK.pl); Object.assign(SLOWNIK.en, PODAGENTY.SLOWNIK.en);
  const { PowrotDoZadan } = vm.runInContext(["13-markdown.js", "35-karty.js", "37-podagenci-pasek.js", "37-zadania.js"].map(zrodloStartu).join("\n") + "\n;({ PowrotDoZadan })", ctx);
  const grupy = ["a", "b", "c"].map((id, i) => ({ id, ts: i, pidy: [], karty: [{ karta: { task_id: id, agent: "jarvo", tytul: `Zlecenie ${id}` } }] }));
  const pasek = (etapy, poza, strona = "up") => {
    Object.assign(karty, Object.fromEntries(Object.entries(etapy).map(([id, e]) => [id, { agent: "jarvo", tytul: `Zlecenie ${id}`, ...(typeof e === "string" ? { etap: e } : e) }])));
    const w = PowrotDoZadan({ grupy, watek: "w", delegacje: [], poza: new Map(poza.map((id) => [id, strona])), pokazZespol: (id) => skoki.push(id) });
    if (!w) return null;
    const teksty = (x) => (Array.isArray(x) ? x.flatMap(teksty) : typeof x === "string" ? [x] : x?.dzieci ? teksty(x.dzieci) : []);
    const guziki = w.dzieci.filter((x) => x && x.typ), guzik = guziki[0];
    return { strzalka: guzik.dzieci.find((x) => x.typ === "i").props.klasa || "", napis: teksty(guzik).join(" "), klik: guzik.props.onClick, ile: guziki.length };
  };
  const wszedzie = ["a", "b", "c"], gotowe = { a: "gotowe", b: "gotowe", c: "gotowe" };
  try {
    for (const [j, napis] of [["pl", "Wróć do zadań 1 zadanie: 1 w toku"], ["en", "Back to tasks 1 task: 1 in progress"]]) {
      T.wymus = j;
      // (a) nic nie trwa, stan nieznany, przeszkoda, którą zajmuje się zespół, albo blok na ekranie: nie ma paska
      for (const etapy of [gotowe, { ...gotowe, b: "czeka" }, { ...gotowe, b: "zablokowana" }, { ...gotowe, b: null }]) assert.strictEqual(pasek(etapy, wszedzie), null);
      assert.strictEqual(pasek({ ...gotowe, b: "pracuje" }, ["a", "c"]), null);
      // (c) jeden trwający blok poza widokiem: sam pasek z jednym przyciskiem; skok do tego bloku
      const jeden = pasek({ ...gotowe, b: "pracuje" }, wszedzie);
      eq([jeden.napis, jeden.ile], [napis, 1]);
      // strzałka pokazuje stronę, po której jest blok
      eq([jeden.strzalka, pasek({ ...gotowe, b: "pracuje" }, wszedzie, "down").strzalka], ["", "is-w-dol"]);
      jeden.klik();
      assert.strictEqual(skoki.pop(), "b");
      // (d) dwa trwające bloki poza widokiem: dalej jeden przycisk, prowadzi do najnowszego (28.12: lista innych zleceń zdjęta)
      const dwa = pasek({ a: "pracuje", b: "gotowe", c: "pracuje" }, wszedzie);
      eq([dwa.napis, dwa.ile], [napis, 1]);
      dwa.klik();
      assert.strictEqual(skoki.pop(), "c");
      // najnowszy na ekranie: pasek prowadzi do starszego trwającego
      pasek({ a: "pracuje", b: "gotowe", c: "pracuje" }, ["a", "b"]).klik();
      assert.strictEqual(skoki.pop(), "a");
    }
  } finally { T.wymus = null; }
});

test("Wróć do zadań: strona bloku zmienia się także po skoku, który omija ekran", () => {
  const o = oknoWatku();
  o.os.pozycje.splice(38, 0, { id: "z", rodzaj: "zespol", karty: [{ karta: { task_id: "t" } }], pidy: [] });
  o.rysuj(); o.rysuj();
  const blok = () => o.wezly().find((x) => x.nazwa === "ZespolJarva"), okna = [];
  let sprzataj, efekty = [];
  const { ZespolJarva } = vm.runInNewContext(["37-zadania.js"].map(zrodloStartu).join("\n") + "\n;({ ZespolJarva })", {
    SLOWNIK: { pl: {}, en: {} }, Zasoby: { daj() {} }, ListaPrac: 0, T, cx: () => "", html: () => null, CSS: { escape: (x) => x }, useEffect: (f) => efekty.push(f),
    useSklep: (f) => f({ karty: { t: { etap: "pracuje", agent: "web", tytul: "Strona" } } }), kartaZadania: (x, k) => k, terazKarty: () => "", nazwaAgenta: (a) => a, tytulKarty: (t) => t, opisEtapu: () => "",
    window: { IntersectionObserver: true }, IntersectionObserver: class { constructor(f, { rootMargin }) { Object.assign(this, { f, gora: parseFloat(rootMargin) }); okna.push(this); } observe() {} disconnect() {} } });
  // przeglądarka woła obserwatora tylko wtedy, gdy zmienia się przecięcie; ekran ma 600 px, blok 100 px
  const polozenie = (top) => { for (const io of okna) { const jest = top < 600 && top + 100 > -io.gora; if (io.jest !== jest) io.f([{ isIntersecting: io.jest = jest }]); } o.rysuj(); };
  const strona = () => o.pasek().poza.get("z") || null;
  ZespolJarva({ ...blok(), ctx: { watek: "w" }, delegacje: [] });
  sprzataj = efekty[0]();
  const wynik = [];
  for (const top of [200, 700, -300, 900, 590, -90]) { polozenie(top); wynik.push(strona()); }
  eq(wynik, [null, "down", "up", "down", null, "up"]);
  sprzataj();
  o.rysuj();
  assert.strictEqual(strona(), null);
});

test("Menu otwarte z doku staje nad swoim przyciskiem i mieści się w oknie", () => {
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  const gora = (h, okno, nad) => {
    const v = [];
    const ctx = vm.createContext({ window: { innerHeight: okno, innerWidth: 390 }, useRef: () => ({ current: { offsetHeight: h, offsetWidth: 300 } }), useWarstwa() {}, useEffect() {},
      useState: (i) => { i = v.push(null) - 1; return [null, (x) => { v[i] = x; }]; }, React: { useLayoutEffect: (f) => f(), Component: class {} }, html: htm.bind((typ, props) => props) });
    vm.runInContext(zrodloStartu("20-ui.js") + "\n;Menu", ctx)({ kotwica: { top: 600, bottom: 644, left: 300 }, pozycje: [], nad });
    assert.strictEqual(v[1], 82);                                   // 300 px z prawej krawędzi okna 390 px
    return v[0];
  };
  assert.strictEqual(gora(120, 844), null);                         // pod przyciskiem jest miejsce
  assert.strictEqual(gora(120, 844, true), 476);                    // z doku zawsze nad, bo pod nim jest pole wiadomości
  assert.strictEqual(gora(120, 700), 476);
  assert.strictEqual(gora(300, 700), 296);
});

test("Podagenci w tle: karta i delegacje jednego zlecenia razem, błędy nie są sukcesem, obcy przebieg osobno", () => {
  const agent = (pid) => ({ id: pid, rodzaj: "agent", agent: "jarvo", przebieg_id: pid, kroki: [{ narzedzie: "delegate_task" }] });
  const karta = { id: "p", rodzaj: "przekazanie", agent: "jarvo", przebieg_id: "r", karta: { task_id: "t", agent: "jarvo", tytul: "Audyt" } };
  const grupy = Os.widok([agent("r"), karta, agent("s")], []).filter((x) => x.rodzaj === "zespol");
  const delegacje = [{ id: "d", przebieg_id: "r", start: 1000, zadania: [
    { nr: 0, stan: "running", czynnosc: "szuka On Deck 2027", narzedzia: 23, bledy: 2 },
    { nr: 2, stan: "completed", koniec: true, etykieta: "Drugi: tech i AI", wynik: "Zrobione: 9 pozycji", czas_s: 828.5 },
  ] }, { id: "e", przebieg_id: "r", zadania: [{ nr: 0, stan: "interrupted", koniec: true }] },
  { id: "f", przebieg_id: "s", zadania: [{ nr: 0, stan: "failed", koniec: true }] }];
  const P = PODAGENTY;
  const [a, b] = grupy.map((g) => P.zadaniaZespolu(g, { t: { etap: "zablokowana", powod: "Awaria" } }, delegacje));
  eq(a.map((x) => x.id), ["t", "d:0", "d:2", "e:0"]);
  eq(b.map((x) => x.etap), ["błąd"]);
  eq([a[1].nazwa, a[1].teraz, a[1].kroki, a[1].z.bledy, P.czasPodagenta(a[1], 1432)],
    ["Podagent 1", "szuka On Deck 2027", 23, 2, 432]);
  eq([a[2].nazwa, a[2].etap, a[2].teraz, a[2].czas_s], ["Drugi: tech i AI", "gotowe", "Zrobione: 9 pozycji", 828.5]);
  assert.strictEqual(a[3].etap, "przerwane");
  assert.strictEqual(P.naglowekZadan(a), "4 zadania: 1 w toku, 1 gotowe, 1 zablokowane, 1 nieudane");
  P.T.wymus = "en";
  assert.strictEqual(P.naglowekZadan(a), "4 tasks: 1 in progress, 1 done, 1 blocked, 1 failed");
  P.T.wymus = "pl";
});

ASYNC_AKT.push(async () => {
  // Podagenci zleceni w trwającej turze: pierwszy odczyt jeszcze ich nie zna, a pasek i tak ma się pokazać po turze.
  const agent = (pid, przebiegi) => ({ id: pid + przebiegi, rodzaj: "agent", agent: "jarvo", przebieg_id: pid, przebiegi, kroki: [{ narzedzie: "delegate_task" }] });
  const grupy = Os.widok([agent("r", ["q", "r"]), agent("r"), agent("s")], []).filter((x) => x.rodzaj === "zespol");
  eq(grupy.map((g) => g.pidy), [["q", "r"], ["s"]]);
  const stan = { karty: {}, przebiegi: { q: { stan: "gotowe" }, r: { stan: "pracuje" }, s: { stan: "pracuje" } } };
  let serwer = [], pokazane, zapytania = 0, czekaja = 0, poprzednie = [], sprzataj;
  const { PowrotDoZadan } = vm.runInNewContext(zrodloStartu("37-zadania.js") + "\n;({ PowrotDoZadan })", {
    SLOWNIK: { pl: {}, en: {} }, Zasoby: { daj() {} }, Os, useSklep: (f) => f(stan),
    useEffect: (f, od) => { if (od.some((x, i) => x !== poprzednie[i])) { sprzataj?.(); poprzednie = od; sprzataj = f(); } },
    setTimeout: () => ++czekaja, clearTimeout() {}, zadanie: async () => { zapytania++; return { delegacje: serwer }; },
  });
  const rysuj = async () => {
    PowrotDoZadan({ grupy, watek: "w1", delegacje: [], poza: new Map(), setDelegacje: (d) => { pokazane = d; } });
    await new Promise(setImmediate);
  };
  await rysuj();
  await rysuj();
  eq([pokazane, zapytania, czekaja], [[], 1, 0]);
  stan.przebiegi.r = { stan: "gotowe" };                            // druga tura dalej trwa
  serwer = [{ przebieg_id: "r", koniec: false, zadania: [] }, { przebieg_id: "obcy", koniec: false, zadania: [] }];
  await rysuj();
  eq([pokazane.map((d) => d.przebieg_id), zapytania, czekaja], [["r"], 2, 1]);
  ile++;
});

test("Hermes: w trakcie myślenia widać tekst kroku i tempo, nie licznik generowania", () => {
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  let s;
  const ctx = vm.createContext({
    Os, T, Czas, Pisanie, plytko, nazwaAgenta: String, isPL: () => T.wymus === "pl",
    React: { memo: (f) => f, useId: () => "krok", useLayoutEffect() {} },
    html: htm.bind((typ, props, ...dzieci) => ({ typ, props, dzieci })), cx: (...a) => a.filter(Boolean).join(" "),
    useSklep: (f) => f(s), sklep: { stan: () => s }, useState: (x) => [typeof x === "function" ? x() : x, () => {}],
    useMemo: (f) => f(), useCallback: (f) => f, useRef: (current) => ({ current }), useEffect() {},
    PrzyciskNaZywo: "device", Przycisk: "button", NaZywo: { ostatnie() {}, ostatnieWatku() {} },
  });
  const kod = ["32-wiadomosc.js", "33-kompozytor.js"].map((p) => fs.readFileSync(path.join(SRC, p), "utf8")).join("\n");
  const { PasekNaZywo, ZywyDymek, PracaTury } = vm.runInContext(kod + "\n;({ PasekNaZywo, ZywyDymek, PracaTury })", ctx);
  const rozwin = (x) => {
    if (Array.isArray(x)) return x.flatMap(rozwin);
    if (!x || !x.typ) return [x];
    if (typeof x.typ === "function") return rozwin(x.typ(x.props));
    return [x, ...x.dzieci.flatMap(rozwin)];
  };
  try {
    for (const [jezyk, mysl, stan, tempo] of [["pl", "Sprawdzam liczby.", "Myśli", "4,5"], ["en", "Checking numbers.", "Thinking", "4.5"]]) {
      T.wymus = jezyk;
      s = { przebiegi: { p: { id: "p", stan: "pracuje", agent: "jarvo", tekst: "", kroki: [] } } };
      const z = (typ, d, k) => { s = Os.zastosujZdarzenie(s, typ, { id: "p", ...d }, k); };
      const k = { ts: 5, komentarz: "", mysl: true, kid: "m", trwa: true };
      z("przebieg.narzedzie", { faza: "start", krok: k }, "e.1");
      z("przebieg.krokd", { kid: "m", tekst: mysl, ostatnie_at: 6 }, "e.2");
      eq(Os.postepGenerowania(s.przebiegi.p, 22), stan);
      z("przebieg.postep", { postep: { strumien: true, tokeny: 52, tps: 4.5 } }, "e.3");
      const p = s.przebiegi.p;
      const dymek = ZywyDymek({ p, ctx: { watek: "w" } });
      const praca = dymek.dzieci.find((x) => x && x.typ === PracaTury);
      assert.ok(rozwin(praca).includes(mysl));
      assert.ok(!dymek.dzieci.some((x) => x?.props?.class === "j-pisze-wrap"));
      const pasek = PasekNaZywo({ przebiegi: [p], watek: "w" });
      eq(pasek.dzieci.find((x) => x?.props?.class === "j-zywo-t").dzieci[0], `${stan} · ${tempo} t/s`);
      z("przebieg.narzedzie", { faza: "zmiana", krok: { ...k, trwa: false, komentarz: mysl }, ostatnie_at: p.postep_at }, "e.4");
      eq(Os.postepGenerowania(s.przebiegi.p, p.postep_at + 6), jezyk === "pl" ? "Generuje · 0:06" : "Generating · 0:06");
    }
  } finally { T.wymus = null; }
});

// ------------------------------------------------------------------------------------------------ podagenci omp
function modulyPodagentow() {
  const POD = ["02-sklep.js", "04-i18n.js", "13-markdown.js", "14-czas.js", "35-karty.js", "37-podagenci.js", "37-podagenci-pasek.js", "37-zadania.js"];
  const kodPod = PRZED + "const L = (pl, en) => (isPL() ? pl : en); const haki = {}; const Strumien = { naZdarzenie(t, f) { haki[t] = f; } };\n"
    + POD.map((f) => `// ---- ${f}\n` + fs.readFileSync(path.join(SRC, f), "utf8")).join("\n")
    + "\nconst krotkoTokeny = (n) => `${Math.round(n / 1e3)}k`;"
    + "\n;({ T, SLOWNIK, sklep, haki, zadaniaZespolu, naglowekZadan, klasaZadan, klasaZadania, podagenciRozmowcy, trwajacePrace, tylkoSubagenci, pracujacychPodagentow, naglowekPaska, czynnoscPodagenta, zuzyciePodagenta, czasPodagenta, krokiLogu, czesciOdpowiedzi, PodgladPomocnika, modelPodagenta, maPodglad, idPodagenta, zastojPodagenta, opisRazem, opisKonca, podpisLinku, zbierzKonce, trescKoncow });";
  return vm.runInContext(kodPod, vm.createContext({ Intl, Date, Math, JSON, URLSearchParams, setTimeout, clearTimeout, console,
    Set, Map, encodeURIComponent, decodeURIComponent, Number, String, Object, Array, RegExp, html: (sz, ...v) => ({ sz: sz.join("§"), v }),
    TrescMd: "TrescMd", PracaTury: "PracaTury" }), { filename: "hq-podagenci.js" });
}
test("32-wiadomosc.js: „karta” floty to zadanie, a w sesjach omp i przy sprzęcie zostaje kartą", () => {
  const z = fs.readFileSync(path.join(SRC, "32-wiadomosc.js"), "utf8");
  const wycinek = z.slice(z.indexOf("const ZNACZNIK_TAK"), z.indexOf("const czekaNaTak"));
  const bez = vm.runInNewContext(`${wycinek};bezZnacznika`, { Os: { ZNACZNIK_ODDAJ: "[[oddaj]]", PROSBA_PLATNOSCI_G: /(?!)/g } });
  assert.strictEqual(bez("Nowa karta czeka.", "jarvo"), "Nowe zadanie czeka.");
  assert.strictEqual(bez("Twoja karta 3D jest gotowa.", "jarvo"), "Twoja karta 3D jest gotowa.");
  assert.strictEqual(bez("Na stronie karty obrócisz ją palcem. [[czeka-na-tak]]", "s:op"), "Na stronie karty obrócisz ją palcem.");
});

test("Inne rozmowy: można zwinąć wyszukiwanie i archiwum, a powrót oddaje fokus przyciskowi filtrów", () => {
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  const sklep = utworzSklep({ rozmowcy: [{}], lista: { porzadek: [], q: "", filtr: "rozmowy", wczytana: true }, inne_otwarte: true });
  let cel;
  const ctx = vm.createContext({
    T, sklep, isPL: () => T.wymus === "pl", React: { memo: (f) => f },
    html: htm.bind((typ, props, ...dzieci) => ({ typ, props, dzieci })), cx: (...a) => a.filter(Boolean).join(" "),
    useSklep: (f) => f(sklep.stan()), useState: (v) => [v], useRef: () => ({}), useWarstwa() {}, useWaskiEkran: () => false,
    useMemo: (f) => f(), useEffect() {}, useCallback: (f) => f, LogoJarvo: "logo", Przycisk: "button", Ikona: "i",
    Fokus: { odloz: (s) => { cel = s; } }, akcje: { filtrListy: (filtr) => sklep.zmien("lista", { filtr, q: "" }) },
  });
  const pasek = vm.runInContext(fs.readFileSync(path.join(SRC, "30-pasek.js"), "utf8") + "\n;ZawartoscPaska", ctx);
  const wezly = (x) => x?.typ ? [x, ...x.dzieci.flat(Infinity).flatMap(wezly)] : [];
  const widok = () => [pasek({ trasa: {} })].flat(Infinity).flatMap(wezly);      // zawartość paska ma kilka korzeni
  const zwin = () => widok().find((x) => x.props?.class === "j-inne").props.onClick();
  try {
    for (const j of ["pl", "en"]) {
      T.wymus = j;
      for (const filtr of ["rozmowy", "archiwum", "kosz"]) {
        sklep.zmien("lista", { filtr, q: "plan" });
        zwin();
        assert.ok(!widok().some((x) => x.typ === "input"));
        zwin();
        assert.strictEqual(widok().find((x) => x.typ === "input").props.value, "plan");
        if (filtr === "rozmowy") continue;
        cel = null;
        widok().find((x) => x.props?.class === "j-link").props.onClick();
        const przycisk = widok().find((x) => x.props?.klasa && `.${x.props.klasa}` === cel);
        assert.strictEqual(przycisk.props.etykieta, T("pasek.wiecej_list"));
        assert.strictEqual(sklep.stan().lista.filtr, "rozmowy");
      }
    }
  } finally { T.wymus = null; }
});

// linia rozmówcy na liście i nagłówek jego rozmowy, narysowane z prawdziwych modułów: [klasa, słowo, dopisek]
function rozmowcaNaEkranie() {
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  const stan = { rozmowcy: [], podagenci: {}, agenci: {}, aplikacje: [] };
  const ctx = vm.createContext({
    T, SLOWNIK: { pl: {}, en: {} }, Czas, isPL: () => T.wymus !== "en", React: { memo: (f) => f }, Zasoby: { daj() {} },
    html: htm.bind((typ, props, ...dzieci) => ({ typ, props, dzieci })), cx: (...a) => a.filter(Boolean).join(" "),
    useSklep: (f) => f(stan), nazwaAgenta: (a) => a, Awatar: "avatar", MenuRozmowcy: "menu",
  });
  const naglowek = zrodloStartu("31-watek.js").match(/^function NaglowekRozmowcy\(.*?^}/ms)[0];
  const M = vm.runInContext(`${["13-markdown.js", "30-pasek.js", "35-karty.js", "37-podagenci.js"].map(zrodloStartu).join("\n")}
    ${naglowek}\n;({ LiniaStanu, NaglowekRozmowcy })`, ctx);
  const wezly = (x) => (Array.isArray(x) ? x.flatMap(wezly) : x?.typ ? [x, ...wezly(x.dzieci)] : []);
  const napis = (x) => (x ? x.dzieci.flat(Infinity).filter((t) => typeof t === "string").join("") : "");
  return (r) => {
    stan.rozmowcy = [r];
    const linia = wezly(M.LiniaStanu({ r })), sygn = wezly(M.NaglowekRozmowcy({ klucz: r.klucz })).find((x) => /^j-sygn/.test(x.props?.class));
    return { lista: [linia[0].props.class, napis(linia[0]), napis(linia[1])], naglowek: [sygn.props.class, napis(sygn), sygn.props.title] };
  };
}

// 27.12 właściciel: „s:gpu: …”, gwiazdki i „Bigshort · BIGSHORT: …” na liście rozmówców
test("Podgląd na liście rozmówców to czysty tekst bez nazwy rozmówcy, przy którym stoi", () => {
  const pokaz = rozmowcaNaEkranie();
  const r = (klucz, nazwa, podglad, nazwa_en) => pokaz({ klucz, cel: nazwa, nazwa, nazwa_en, zaplecze: klucz.startsWith("s:") ? "omp" : "hermes", stan: "wolny", inne: 0, podglad }).lista[2];
  try {
    for (const j of ["pl", "en"]) {
      T.wymus = j;
      assert.strictEqual(r("s:gpu", "Kernel", "s:gpu: Sprawdzam Ult: autor porównuje się"), "Sprawdzam Ult: autor porównuje się");
      assert.strictEqual(r("f:jarvo", "Jarvo", "Jarvo: **Zleciłem Sherlockowi research Reddita.** Sprawdzi `6` społeczności: * Uruchamianiu"), "Zleciłem Sherlockowi research Reddita. Sprawdzi 6 społeczności: Uruchamianiu");
      assert.strictEqual(r("f:b", "Bigshort", "Bigshort · BIGSHORT: SEDNO: 274 okazje. • en…"), "274 okazje. • en…");
      assert.strictEqual(r("f:w", "Workout", "Workout · Workout: podsumowanie tygodnia: SEDNO: ## +35 XP, **ucięte…"), "podsumowanie tygodnia: +35 XP, ucięte…");
      assert.strictEqual(r("s:proba", "Próba silników", "Test engines: done", "Test engines"), "done");
      // zdanie, które nazwą się tylko zaczyna, i mnożenie zostają
      assert.strictEqual(r("f:jarvo", "Jarvo", "Jarvo: Jarvo działa, 2 * 3 = 6"), "Jarvo działa, 2 * 3 = 6");
      assert.strictEqual(r("s:op", "Operator", "Ty: zrób"), j === "pl" ? "Ty: zrób" : "You: zrób");
      // odpowiedź agenta nie może wyglądać jak wiadomość właściciela
      for (const t of ["Ty: zgadzam się", "You: I agree", "„Ty: zgadzam się”", "ty : tak"]) assert.strictEqual(r("f:jarvo", "Jarvo", `Jarvo: ${t}`), `Jarvo: ${t}`);
      assert.strictEqual(r("f:jarvo", "Jarvo", "Jarvo: SEDNO: **Ty:** zgadzam się"), "Jarvo: Ty: zgadzam się");
      assert.strictEqual(r("f:h", "Hacker", "Hacker · radar: Ty: tak", "Hackathon hunter"), "radar: Ty: tak");
    }
  } finally { T.wymus = null; }
});

test("wklejona wiadomość agenta: cytat osobno, słowa właściciela osobno, nic nie ginie", () => {
  const ctx = vm.createContext({ React: { memo: (f) => f }, html: (s, ...v) => ({ s: s.join("|"), v }), renderujInline: (w) => w, Md: { linki: (t) => t },
    Czas: { godzina: () => "09:15" } });
  vm.runInContext(fs.readFileSync(path.join(SRC, "32-wiadomosc.js"), "utf8") + "\n;globalThis.trescZCytatami = trescZCytatami;", ctx);
  const tekst = "hej\nTort czeka na zdjęcia. wrzuć\n1. Cennik gotowy.";
  const w = ctx.trescZCytatami(tekst, [{ od: 4, do: 26, kto: "Operator", kiedy: 1 }, { od: 33, do: 50, kto: null, kiedy: 0 }]);
  eq(w.map((x) => [x.s.includes("j-cytat"), x.v[x.v.length - 1]]),
    [[false, "hej"], [true, "Tort czeka na zdjęcia."], [false, "wrzuć"], [true, "1. Cennik gotowy."]]);
  eq(ctx.trescZCytatami(tekst, undefined), tekst);
});

// ------------------------------------------------------------------------------------------------ lista a otwarta rozmowa
// 27.12 właściciel: „po lewej pokazuje się, że już jest odpowiedź i powiadomienie, a na czacie nie ma jeszcze”. Prawdziwy
// strumień (11-strumien.js), akcje (16-akcje.js) i efekt otwarcia rozmowy (31-watek.js) z atrapą serwera i własnym
// zegarem: serwer rozsyła `watek.zmiana` wszystkim, a `watek.os` tylko subskrybentom wątku, jak strumien.rs.
{
  const kodRozm = PRZED.replace("const React = {", "const React = { memo: (f) => f, Fragment: 'F', useLayoutEffect() {},")
    .replace(/const nazwaAgenta = .*/, "")
    + ["02-sklep.js", "04-i18n.js", "15-os.js", "11-strumien.js", "16-akcje.js", "31-watek.js"].map((f) => fs.readFileSync(path.join(SRC, f), "utf8")).join("\n")
    + "\n;({ T, sklep, Os, Strumien, akcje, Watek, EFEKTY });";
  const swiat = () => {
    let teraz = 1e12, nr = 0;
    const zegary = new Map(), sluchacze = {};
    const setTimeout = (f, ms = 0) => { zegary.set(++nr, { f, at: teraz + ms }); return nr; };
    const clearTimeout = (n) => { zegary.delete(n); };
    const po = (ms, f) => new Promise((ok, zle) => setTimeout(() => { try { ok(f()); } catch (e) { zle(e); } }, ms));
    const S = { watki: {}, seq: 0, ramki: [], sub: new Set(), es: null, os: 40, watek: 10, post: 5, siec: true, dziennik: [] };
    const wid = (d) => d.watek_id;
    S.nadaj = (typ, d) => {
      const z = { typ, d, id: `e.${++S.seq}` };
      S.ramki.push(z);
      if (S.es && (!wid(d) || S.sub.has(wid(d)))) S.es.daj(z);
    };
    // wiadomość agenta: wiersz w bazie, `watek.os` do subskrybentów i `watek.zmiana` do wszystkich (obserwator.rs)
    S.wiadomosc = (w, id, tekst) => {
      const x = (S.watki[w] = S.watki[w] || { poz: [], akt: 0 });
      x.poz.push({ id, rodzaj: "agent", agent: "jarvo", ts: teraz / 1000, tekst });
      x.akt = teraz / 1000;
      S.nadaj("watek.os", { watek_id: w });
      S.nadaj("watek.zmiana", { watek: { id: w, aktywnosc_at: x.akt, podglad: tekst } });
    };
    class EventSource {
      constructor(url) {
        this.readyState = 1; this.f = {};
        const q = new URLSearchParams(url.split("?")[1]);
        S.sub = new Set((q.get("watki") || "").split(",").filter(Boolean));
        S.es = this;
        const od = q.get("od");
        setTimeout(() => {
          this.f.hello({ data: JSON.stringify({ epoka: "e", kursor: `e.${S.seq}` }), lastEventId: "" });
          if (od) for (const z of S.ramki) if (Number(z.id.slice(2)) > Number(od.slice(2)) && (!wid(z.d) || S.sub.has(wid(z.d)))) this.daj(z);
        }, 5);
      }
      addEventListener(t, f) { this.f[t] = f; }
      close() { this.readyState = 2; if (S.es === this) S.es = null; }
      daj(z) { setTimeout(() => { if (S.es === this) this.f[z.typ]({ data: JSON.stringify(z.d), lastEventId: z.id }); }, 1); }
    }
    const siec = () => { if (!S.siec) throw Object.assign(new Error("siec"), { status: 0 }); };
    const api = {
      rozmowy: {
        wez: (w) => po(S.watek, () => { siec(); return { seq: `e.${S.seq}`, watek: { id: w, aktywnosc_at: S.watki[w].akt } }; }),
        os: (w, { po: od, trwa } = {}) => {
          S.dziennik.push({ t: teraz, w, od: od || null });
          if (!S.siec) return po(1, siec);
          const poz = S.watki[w].poz.slice(), i = od ? Number(od) : Math.max(0, poz.length - 80), str = poz.slice(i, i + 80);
          const znane = od && trwa ? poz.slice(0, i).filter((x) => x.wpis && trwa.split(",").includes(String(x.wpis.seq))) : [];
          return po(S.os, () => ({ pozycje: znane.concat(str), przed: i > 0 && !od ? "0" : null, po: String(i + str.length) }));
        },
      },
      subskrypcje: (_k, { watki }) => po(S.post, () => { S.sub = new Set(watki); if (S.bezOdpowiedzi) throw new Error("siec"); }),
    };
    const document = { visibilityState: "visible", addEventListener: (t, f) => { (sluchacze[t] = sluchacze[t] || new Set()).add(f); },
      removeEventListener: (t, f) => sluchacze[t] && sluchacze[t].delete(f) };
    const Zegar = class extends Date { static now() { return teraz; } };
    const ctx = vm.createContext({ Intl, Date: Zegar, Math, JSON, URLSearchParams, setTimeout, clearTimeout, console, Set, Map, WeakMap, Promise, Error,
      encodeURIComponent, decodeURIComponent, Number, String, Object, Array, RegExp, Infinity, TextDecoder, AbortController, EventSource, api, document,
      crypto: { getRandomValues: (a) => a.map((_, i) => i * 37) }, navigator: {}, basePath: () => "", API_ROOT: "/api", zTokenem: () => false,
      requestAnimationFrame: (f) => setTimeout(f, 16), cancelAnimationFrame: clearTimeout, useState: (v) => [typeof v === "function" ? v() : v, () => {}],
      useCallback: (f) => f, useKartyWatku: () => {}, html: () => null, cx: () => "",
      Spinner: 0, Ikona: 0, Pusto: 0, Przycisk: 0, ElementOsi: 0, PasekPodagentow: 0, Kompozytor: 0, czekaNaTak: () => false });
    ctx.window = { addEventListener() {}, removeEventListener() {} };
    const M2 = vm.runInContext(kodRozm, ctx, { filename: "hq-rozmowa.js" });
    M2.Strumien.start();
    M2.Strumien.naZdarzenie("watek.zmiana", (d) => M2.akcje.poZmianie && M2.akcje.poZmianie(d.watek));       // jak 90-app.js
    const czekaj = async (ms) => {
      const koniec = teraz + ms;
      for (;;) {
        for (let i = 0; i < 25; i++) await null;
        const n = [...zegary].filter(([, z]) => z.at <= koniec).sort((a, b) => a[1].at - b[1].at || a[0] - b[0])[0];
        if (!n) break;
        zegary.delete(n[0]); teraz = Math.max(teraz, n[1].at); n[1].f();
      }
      teraz = koniec;
    };
    const otworz = (w) => { M2.EFEKTY.length = 0; M2.Watek({ id: w }); return M2.EFEKTY.find((f) => (f.od || []).length === 1 && f.od[0] === w && String(f).includes("otworzWatek"))(); };
    const widac = (w) => ((M2.sklep.stan().os[w] || {}).pozycje || []).map((p) => p.id);
    const zdarzenie = (t) => [...(sluchacze[t] || [])].forEach((f) => f({}));
    return { S, M: M2, czekaj, otworz, widac, document, zdarzenie, teraz: () => teraz };
  };
  const rozmowa = (nazwa, f) => { for (const [j, tekst] of [["pl", "Gotowe, wynik jest w pliku."], ["en", "Done, the result is in the file."]]) {
    ASYNC.push((async () => { const x = swiat(); x.M.T.wymus = j; x.S.wiadomosc("w_j", "m1", tekst); x.S.wiadomosc("w_k", "k1", tekst); await x.czekaj(50); try { await f(x, tekst); } catch (e) { e.message = `${nazwa} [${j}]: ${e.message}`; throw e; } })());
  } };

  rozmowa("otwarcie rozmowy pyta o oś od razu, nie po subskrypcji", async ({ S, czekaj, otworz, widac, teraz }) => {
    S.post = 1500;
    const t0 = teraz();
    otworz("w_j");
    await czekaj(60);
    assert.strictEqual(S.dziennik[0].t - t0, 0);
    eq(widac("w_j"), ["m1"]);
  });

  rozmowa("otwarta rozmowa na końcu: odpowiedź przychodzi raz, bez drugiego odczytu całej osi", async ({ S, czekaj, otworz, widac }, tekst) => {
    otworz("w_j");
    await czekaj(3000);
    const n = S.dziennik.length;
    S.wiadomosc("w_j", "m2", tekst);
    await czekaj(60);
    eq(widac("w_j"), ["m1", "m2"]);
    eq(S.dziennik.slice(n).map((x) => x.od), ["1"]);
  });

  rozmowa("odpowiedź w rozmowie otwartej wcześniej jest w niej przed wejściem", async ({ S, M, czekaj, otworz, widac }, tekst) => {
    // 27.12 12:51: odpowiedź Jarva, gdy właściciel pisał u Kernela; po przejściu do Jarva stara treść stała do końca odczytu
    const zamknij = otworz("w_j");
    await czekaj(3000);
    zamknij();
    otworz("w_k");
    await czekaj(3000);
    S.wiadomosc("w_j", "m2", tekst);
    await czekaj(100);
    eq(widac("w_j"), ["m1", "m2"]);
    assert.strictEqual(M.sklep.stan().os.w_j.akt, S.watki.w_j.akt);
    S.os = 10000;                              // wejście: pełny odczyt trwa, a treść już jest
    otworz("w_j");
    await czekaj(20);
    eq(widac("w_j"), ["m1", "m2"]);
    await czekaj(20000);
    eq(widac("w_j"), ["m1", "m2"]);
  });

  // przejścia szybsze niż sieć: serwer na końcu zna otwartą rozmowę, a nowa odpowiedź przychodzi strumieniem
  rozmowa("powrót do rozmowy, zanim serwer przyjął poprzednią zmianę, nie urywa strumienia", async ({ S, czekaj, otworz }) => {
    let zamknij = otworz("w_j");
    await czekaj(3000);
    S.post = 300;
    zamknij(); zamknij = otworz("w_k");
    await czekaj(150);
    zamknij(); otworz("w_j");
    await czekaj(2000);
    eq([...S.sub], ["w_j"]);
  });
  rozmowa("starsza zmiana, która doszła po nowszej, nie zostaje na serwerze", async ({ S, czekaj, otworz }) => {
    S.post = 500;
    const zamknij = otworz("w_j");
    await czekaj(150);
    S.post = 20;
    zamknij(); otworz("w_k");
    await czekaj(2000);
    eq([...S.sub], ["w_k"]);
  });
  rozmowa("zmiana bez odpowiedzi serwera: powrót do poprzedniej rozmowy zgłasza ją jeszcze raz", async ({ S, czekaj, otworz }) => {
    let zamknij = otworz("w_j");
    await czekaj(3000);
    S.bezOdpowiedzi = true;
    zamknij(); zamknij = otworz("w_k");
    await czekaj(1000);
    eq([...S.sub], ["w_k"]);
    S.bezOdpowiedzi = false;
    zamknij(); otworz("w_j");
    await czekaj(1000);
    eq([...S.sub], ["w_j"]);
  });

  rozmowa("powrót nie pobiera ponownie strony i zachowuje brakującą odpowiedź", async ({ S, czekaj, otworz, widac }, tekst) => {
    const zamknij = otworz("w_j");
    await czekaj(300);
    zamknij();
    await czekaj(300);
    const n = S.dziennik.length;
    S.watki.w_j.poz.push({ id: "m2", rodzaj: "agent", agent: "jarvo", tekst });
    otworz("w_j");
    await czekaj(300);
    eq(widac("w_j"), ["m1", "m2"]);
    assert.ok(S.dziennik.slice(n).every(({ od }) => od !== null));
  });
  rozmowa("kompresja skończona po wyjściu z rozmowy nie kręci się po powrocie i nie ukrywa następnych", async ({ S, M, czekaj, otworz, widac, teraz }) => {
    const od = teraz() / 1000, wpis = (dane) => ({ id: "c1", rodzaj: "system", ts: od,
      wpis: { id: "c1", seq: 2, rodzaj: "system", utworzony_at: od, dane: { typ: "komenda", komenda: "compact", start_at: od, ...dane } } });
    S.watki.w_j.poz.push(wpis({ trwa: true }));
    const zamknij = otworz("w_j");
    await czekaj(300);
    zamknij();
    S.watki.w_j.poz[1] = wpis({ kompresja: { przed: 90000, po: 10000, procent: 10, czas: od + 1 } });
    S.watki.w_j.poz.push({ id: "k2", rodzaj: "kompresja", ts: od + 600 });
    otworz("w_j");
    await czekaj(300);
    const os = M.sklep.stan().os.w_j;
    eq(widac("w_j"), ["m1", "c1", "k2"]);
    assert.ok(!os.pozycje[1].wpis.dane.trwa);
    eq(M.Os.widok(os.pozycje, []).map((x) => x.id), ["m1", "c1", "k2"]);
    // odpowiedź sprzed końca komendy, która dotarła po nim, nie cofa wyniku
    assert.ok(!M.Os.osStrona(os, { po: "9", pozycje: [wpis({ trwa: true })] }, "po").pozycje[1].wpis.dane.trwa);
  });
  rozmowa("odpowiedź sprzed przyjęcia subskrypcji nie ginie", async ({ S, czekaj, otworz, widac }, tekst) => {
    S.post = 5000;
    otworz("w_j");
    await czekaj(3000);
    S.nadaj = ((f) => (typ, d) => { if (typ !== "watek.zmiana") f(typ, d); })(S.nadaj);          // sam brak ramki wątku
    S.wiadomosc("w_j", "m2", tekst);
    await czekaj(4000);
    eq(widac("w_j"), ["m1", "m2"]);
  });

  rozmowa("powrót z tła: odpowiedź z czasu bez subskrypcji dochodzi raz", async ({ S, czekaj, otworz, widac, document, zdarzenie }, tekst) => {
    otworz("w_j");
    await czekaj(3000);
    document.visibilityState = "hidden";
    S.sub = new Set();                         // lider zapomniał wątek zamrożonej karty
    const es = S.es; S.es = null;              // i nic do niej nie przyszło
    S.wiadomosc("w_j", "m2", tekst);
    S.es = es;
    await czekaj(500);
    document.visibilityState = "visible";
    zdarzenie("visibilitychange");
    await czekaj(1000);
    eq(widac("w_j"), ["m1", "m2"]);
  });

  rozmowa("zerwane połączenie: brakująca odpowiedź jest ponawiana po id, bez duplikatu", async ({ S, czekaj, otworz, widac }, tekst) => {
    otworz("w_j");
    await czekaj(3000);
    S.siec = false;                            // ramka doszła, a zapytanie o treść już nie
    S.wiadomosc("w_j", "m2", tekst);
    await czekaj(4000);
    eq(widac("w_j"), ["m1"]);
    S.siec = true;
    await czekaj(8000);
    eq(widac("w_j"), ["m1", "m2"]);
    S.wiadomosc("w_j", "m3", tekst);
    await czekaj(500);
    eq(widac("w_j"), ["m1", "m2", "m3"]);
    assert.strictEqual(S.dziennik.filter((x) => !x.od).length, 1);
  });

  rozmowa("oś odczytana przed ramką, którą `seq` migawki uznaje za znaną, i tak dostaje wiadomość", async ({ S, czekaj, otworz, widac }, tekst) => {
    otworz("w_j");
    await czekaj(3000);
    S.os = 300;
    S.nadaj("reset", {});
    await czekaj(2);                           // oś już odczytana, wątek (z `seq`) jeszcze nie
    S.wiadomosc("w_j", "m2", tekst);
    await czekaj(1000);
    eq(widac("w_j"), ["m1", "m2"]);
  });

  rozmowa("po długiej nieobecności dochodzą wszystkie brakujące wiadomości, także ponad jedną stronę", async ({ S, czekaj, otworz, widac }, tekst) => {
    otworz("w_j")();
    await czekaj(3000);
    const nadaj = S.nadaj;
    S.nadaj = () => {};
    for (let i = 2; i < 200; i++) S.wiadomosc("w_j", `m${i}`, tekst);
    S.nadaj = nadaj;
    S.wiadomosc("w_j", "m200", tekst);
    await czekaj(1000);
    eq(widac("w_j"), Array.from({ length: 200 }, (_, i) => `m${i + 1}`));
  });
}

const wspolnyOdczyt = fs.readFileSync(path.join(SRC, "00-base.js"), "utf8").split("function czytajRaz")[1].split("const Zasoby =")[0];
const czytajRaz = vm.runInNewContext(`(function czytajRaz${wspolnyOdczyt})`);
ASYNC.push((async () => {
  let ile = 0;
  const ctx = vm.createContext({ czytajRaz, Zasoby: { daj() {} }, SLOWNIK: { pl: {}, en: {} },
    api: { rozmowy: { krok: async () => ({ krok: { gotowy: ++ile > 1 } }) } } });
  vm.runInContext(fs.readFileSync(path.join(SRC, "32-krok-szczegoly.js"), "utf8"), ctx);
  await Promise.all([ctx.odczytajKrok("a", "b"), ctx.odczytajKrok("a", "b")]);
  assert.strictEqual(ile, 1);
  assert.ok((await ctx.odczytajKrok("a", "b")).gotowy);
  await ctx.odczytajKrok("a", "b");
  assert.strictEqual(ile, 2);
})());

ASYNC.push((async () => {
  let status = "running", ile = 0;
  const ctx = vm.createContext({ czytajRaz, Zasoby: { daj() {} }, React: {}, SLOWNIK: { pl: {}, en: {} },
    api: { karty: { wez: async () => { ile++; return { karta: { pytanie: "a", przebieg: [{ kroki: [{ status }] }] } }; } } } });
  vm.runInContext(fs.readFileSync(path.join(SRC, "35-karty.js"), "utf8"), ctx);
  await Promise.all([ctx.pobierzPrzebieg("x"), ctx.pobierzPrzebieg("x")]);
  assert.strictEqual(ile, 1);
  assert.strictEqual(vm.runInContext("przebiegiKart.size", ctx), 0);
  status = "done";
  await ctx.pobierzPrzebieg("x");
  eq(vm.runInContext('przebiegiKart.get("x").dane', ctx), { przebieg: [{ kroki: [{ status }] }] });
})());

ASYNC.push((async () => {
  let ile = 0;
  const ctx = vm.createContext({ czytajRaz, Zasoby: { daj() {} }, SLOWNIK: { pl: {}, en: {} },
    api: { fileBlob: async () => ({ text: async () => String(++ile) }) } });
  vm.runInContext(fs.readFileSync(path.join(SRC, "34-plik-podglad.js"), "utf8"), ctx);
  eq(await Promise.all([ctx.tekstPliku("a"), ctx.tekstPliku("a")]), ["1", "1"]);
  const nowy = ctx.tekstPliku("a");
  assert.strictEqual(vm.runInContext('podgladyTekstu.get("a").dane', ctx), "1");
  assert.strictEqual(await nowy, "2");
})());

test("Ramka Hermesa od początku pokazuje nazwę strony", () => {
  for (const tytul of ["Modele", "Models"]) {
    let gotowa = false;
    const ctx = vm.createContext({ Zasoby: { daj() {} }, SLOWNIK: { pl: {}, en: {} }, useRef: () => ({}), basePath: () => "",
      useState: () => [gotowa, (x) => { gotowa = x; }], Spinner: "spinner", html: require(path.join(SRC, "..", "vendor", "htm.umd.js")).bind((typ, props, ...dzieci) => ({ typ, props, dzieci })) });
    vm.runInContext(zrodloStartu("62-ustawienia.js"), ctx);
    const ramka = () => ctx.Osadzona({ tytul, sciezka: "/models" }).dzieci;
    const [stan, iframe] = ramka();
    assert.strictEqual(stan.props.role, "status");
    assert.ok(stan.dzieci.includes(tytul));
    iframe.props.onLoad();
    assert.ok(!ramka()[0]);
  }
});

ASYNC.push((async () => {
  const wywolania = [];
  const ctx = vm.createContext({ czytajRaz, Zasoby: { daj() {} }, React: {}, SLOWNIK: { pl: {}, en: {} },
    zadanie: async (m, url) => { wywolania.push([m, url]); return { linie: ["1"] }; } });
  const { pobierzDziennik, dziennikiPodagentow, kluczDziennika } = vm.runInContext(zrodloStartu("37-zadania.js")
    + "\n;({ pobierzDziennik, dziennikiPodagentow, kluczDziennika })", ctx);
  const z = { did: "d", id: "d:1", z: { nr: 1 }, stan: "gotowe" };
  await Promise.all([pobierzDziennik("w", z), pobierzDziennik("w", z)]);
  eq(wywolania, [["GET", "/rozmowy/w/podagenci/d/1"]]);
  eq(dziennikiPodagentow.get(kluczDziennika("w", z)).dane.linie, ["1"]);
  assert.ok(!dziennikiPodagentow.has(kluczDziennika("inne", z)));
})());

test("Podgląd: miniatura bez drugiego pobrania, kopia dopiero po odczycie pliku", () => {
  const htm = require(path.join(SRC, "..", "vendor", "htm.umd.js"));
  for (const jezyk of ["pl", "en"]) {
    const obrazki = [];
    const ctx = vm.createContext({ Zasoby: { daj() {} }, SLOWNIK: { pl: {}, en: {} }, useHost: () => ({}), useUwaga: () => [],
      useObrazPliku: (p) => { if (p) obrazki.push(p); }, useBlobUrl() {}, useAdresPliku() {}, useWersje() {}, useRef: () => ({}), useEffect() {},
      useState: (v) => [v], akcjePliku: () => [], Przycisk: "button", Okno: "okno", hostPathOf: (p) => p, cx: () => "",
      T: () => jezyk === "pl" ? "Kopiuj całość" : "Copy all", html: htm.bind((typ, props, ...dzieci) => ({ typ, props, dzieci })) });
    const okno = vm.runInContext(zrodloStartu("34-plik-podglad.js") + '\n;podgladyTekstu.set("a", { dane: "stary" }); OknoPodgladu', ctx);
    const obraz = okno({ plik: { path: "b", kind: "image", miniatura: "blob:b" } });
    eq(obrazki, []);
    assert.strictEqual(obraz.dzieci[1].dzieci[0].props.src, "blob:b");
    const tekst = okno({ plik: { path: "a", kind: "text" } });
    assert.strictEqual(tekst.dzieci[1].dzieci[0].dzieci[0], "stary");
    const kopiuj = tekst.props.stopka.dzieci.flat().find((x) => x?.typ === "button");
    assert.strictEqual(kopiuj.props.disabled, true);
    assert.strictEqual(kopiuj.props.onClick, undefined);
  }
});

test("Szczegóły kroku: do nadejścia wyniku widać opis zamiast pustego wiersza", () => {
  for (const skrotKroku of ["Czytam opis · 2 s", "Reading description · 2 s"]) {
    const ctx = vm.createContext({ Zasoby: { daj() {} }, SLOWNIK: { pl: {}, en: {} }, useEffect() {},
      useState: (x) => [typeof x === "function" ? x() : x], html: require(path.join(SRC, "..", "vendor", "htm.umd.js")).bind((typ, props, ...dzieci) => ({ typ, props, dzieci })) });
    const krok = vm.runInContext(zrodloStartu("32-krok-szczegoly.js") + "\n;KrokSzczegoly", ctx);
    const widok = krok({ id: "sz", krokRef: "r", watek: "w", skrotKroku });
    assert.ok(widok.dzieci.some((x) => x?.dzieci?.includes(skrotKroku)));
  }
});

ASYNC.push((async function przygotowaniePakietuRaz() {
  const zegary = [], skrypty = [], odczyty = [];
  const ctx = vm.createContext({ htm: require(path.join(SRC, "..", "vendor", "htm.umd.js")), setTimeout: (f) => zegary.push(f), navigator: { connection: {} },
    document: { currentScript: { src: "/z/rdzen.js" }, createElement: () => ({}), body: { appendChild: (el) => skrypty.push(el) } },
    window: { addEventListener() {}, __HERMES_PLUGIN_SDK__: { React: { createContext() {} }, hooks: {} } } });
  const z = vm.runInContext(zrodloStartu("00-base.js").replace('"@@PAKIETY@@"', JSON.stringify({ mozg: { js: "mozg.js" } })) + "\n;Zasoby", ctx);
  const porcja = async () => { zegary.splice(0).forEach((f) => f()); await new Promise((ok) => setImmediate(ok)); };
  z.wTle(["mozg"]);
  ctx.navigator.connection.saveData = true;
  await porcja();
  assert.strictEqual(skrypty.length, 0);
  ctx.navigator.connection.saveData = false;
  z.wTle(["mozg"]); z.wTle(["mozg"]);
  await porcja();
  assert.strictEqual(skrypty.length, 1);
  ctx.window.__JARVO_W__.__pakiet("mozg", { przygotuj_mozg: () => odczyty.push("graf") }, () => {});
  skrypty[0].onload();
  await new Promise((ok) => setImmediate(ok));
  eq(odczyty, []);
  await porcja();
  eq(odczyty, ["graf"]);
  assert.strictEqual(zegary.length, 0);
})());


(async () => {
  for (const f of [...ASYNC_AKT, ...ASYNC.map((x) => () => x)]) try { await f(); ile++; } catch (e) { blad("async", e); }
  console.log(`${BLEDY.length ? "błędy: " + BLEDY.length + ", " : ""}ok ${ile}`);
})();
