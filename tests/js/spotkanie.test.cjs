// Pierwsze spotkanie (37-poznajmy.js, scena 37-budynek*.js, głos 36-glos.js) w node, bez przeglądarki; uruchamia
// tests/test_spotkanie.py. Teksty i osoby są zmyślone.
const fs = require("fs");
const path = require("path");
const vm = require("vm");
const assert = require("assert");

const SRC = path.join(__dirname, "..", "..", "hq", "web", "src");
const czytaj = (f) => fs.readFileSync(path.join(SRC, f), "utf8");
const PLIKI = ["02-sklep.js", "03-trasa.js", "04-i18n.js", "18-kroki-modelu.js", "37-poznajmy.js"];
const pamiec = new Map();
const PRZED = `const React = {}; const useMemo = (f) => f(); const useRef = (v) => ({ current: v }); const useEffect = () => {};
let HQ_LANG = null; const isPL = () => T.wymus !== "en"; const Zasoby = { daj() {}, wczytaj: async () => {} };\n`;
const PO = "\n;({ T, SLOWNIK, Pamiec, Instalacja, jezykNaStart, szkicPoznania, poznanieOtwarte, POZNANIE_SZKIC, POZNANIE_POMINIETE, celPoznania, zajecieZTekstu, bladTekst, Poznanie, kwestiaPoznania, mowaPoznania, POZNANIE_MOWA, krokModelu, KROKI_MODELU, mozgLokalnyGotowy, mozgLokalnyJednoZdanie, mozgLokalnyPredkosc, mozgLokalnyEta });";
const M = vm.runInContext(PRZED + PLIKI.map(czytaj).join("\n") + PO, vm.createContext({ Intl, Date, Math, JSON, URLSearchParams, setTimeout, clearTimeout, console, Set, Map,
  encodeURIComponent, decodeURIComponent, Number, String, Object, Array, RegExp,
  localStorage: { getItem: (k) => (pamiec.has(k) ? pamiec.get(k) : null), setItem: (k, v) => pamiec.set(k, String(v)), removeItem: (k) => pamiec.delete(k) } }), { filename: "spotkanie.js" });
const { T, SLOWNIK, Poznanie, kwestiaPoznania, mowaPoznania, POZNANIE_MOWA } = M;

let ile = 0;
const ASYNC = [];
function test(nazwa, f) {
  try { f(); ile++; } catch (e) { console.error(`BŁĄD: ${nazwa}\n${e.stack}`); process.exit(1); }
}
const eq = (a, b, opis) => assert.deepStrictEqual(JSON.parse(JSON.stringify(a)), JSON.parse(JSON.stringify(b)), opis);

// scena 16-bit bez przeglądarki: pakiet „budynek” w jednym zakresie, jak w zbudowanym pliku
const BUDYNEK = ["37-budynek.js", "37-budynek-pokaz.js", "37-budynek-postac.js", "37-budynek-rekwizyty.js"].map((f) => fs.readFileSync(path.join(SRC, f), "utf8")).join("\n");
const budynek = (co) => vm.runInContext(`(() => { ${BUDYNEK}\n;return { ${co} }; })()`, vm.createContext({ Zasoby: { daj() {} } }));

test("język na start: nowej osobie wybiera przeglądarka, a kto ma panel albo wybrał język, temu nic się nie zmienia", () => {
  const nowa = { gotowosc: { profil_wlasciciela: false }, wlasciciel: { imie: "", jezyk: "pl" } };
  const ma = (jezyk) => ({ gotowosc: { profil_wlasciciela: true }, wlasciciel: { imie: "Ola", jezyk } });
  for (const [jezyki, jest] of [[["pl-PL", "en-US"], "pl"], [["pl"], "pl"], [["en-US", "pl-PL"], "en"], [["de-DE"], "en"], [[undefined], "en"]]) assert.strictEqual(M.jezykNaStart(nowa, null, jezyki), jest, String(jezyki));
  assert.strictEqual(M.jezykNaStart(nowa, "pl", ["en-US"]), null);                 // wybrany wcześniej
  assert.strictEqual(M.jezykNaStart(ma("pl"), null, ["en-US"]), null);             // spotkanie już było
  assert.strictEqual(M.jezykNaStart({ ...ma(), wlasciciel: { imie: "Ola" } }, null, ["en-US"]), null);      // starszy serwer
  assert.strictEqual(M.jezykNaStart(ma("en"), null, ["pl-PL"]), "en");             // drugie urządzenie po spotkaniu po angielsku
  assert.strictEqual(M.jezykNaStart(ma("en"), "pl", ["en-US"]), null);
  assert.strictEqual(M.jezykNaStart({ gotowosc: null }, null, ["en-US"]), null);
});

test("zmiana języka w połowie spotkania: gotowe odpowiedzi i błędy mówią w nowym, własne słowa zostają", () => {
  T.wymus = "en";
  assert.strictEqual(M.celPoznania("Więcej klientów"), "More customers");
  assert.strictEqual(M.celPoznania("otworzyć drugi lokal"), "otworzyć drugi lokal");
  eq(M.zajecieZTekstu("Uczę się"), { status: "nauka" });
  eq(M.zajecieZTekstu("piekę chleb"), { zajecie: "piekę chleb" });
  const blad = { status: 500, tekst: () => T("poz.blad_zapisu") };
  const po = [M.bladTekst(blad), M.bladTekst("poz.chatgpt_wygasl"), M.bladTekst({ status: 0 }), M.bladTekst(null)];
  T.wymus = "pl";
  eq(po, [SLOWNIK.en["poz.blad_zapisu"], SLOWNIK.en["poz.chatgpt_wygasl"], SLOWNIK.en["blad.siec"], ""]);
  assert.strictEqual(M.celPoznania("More customers"), "Więcej klientów");
});

test("scena: jeden piksel atlasu to jeden piksel sceny, a rekwizyty z kodu są w atlasie", () => {
  // atlasy czyta jedno drawImage bez rozmiaru, a na ekran idzie tylko putImageData
  assert.deepStrictEqual(BUDYNEK.match(/drawImage\([^)]*\)/g), ["drawImage(im, 0, 0)"]);
  assert.ok(!/imageSmoothing|\.scale\(|createImageBitmap/.test(BUDYNEK));
  const { rekw, postac, zapal } = budynek("rekw: BUD_REKWIZYTY, postac: BUD_POSTAC, zapal: BUD_ZAPAL");
  for (const [, n] of BUDYNEK.matchAll(/\b(?:stoi|rekw)\("([a-z-]+)"\s*(\+)?/g)) assert.ok(Object.keys(rekw.pola).some((k) => k === n || k.startsWith(`${n}-`)), `brak rekwizytu ${n}`);
  for (const k of ["glowa", "oczy", "luz", "wskazuje", "trzyma", "macha", "macha2", "radosc", "biodro", ...zapal.pozy.map(([, poza]) => poza)]) assert.ok(postac.klatki.includes(k), k);
});

test("tablica w biurze: każdy napis, ikona i krzyżyk mieści się w polu i nie wchodzi na inny", () => {
  const { plan, ikony, lamanie } = budynek("plan: budPlan, ikony: BUD_IKONY, lamanie: budLamanie");
  const e = (rodzaj, opis, tekst, stala = true) => ({ klucz: `${rodzaj}:${tekst}`, rodzaj, opis, tekst, stala });
  const zestawy = [["zajęcie", "firma", "cel", "Buduję własną flotę agentów i uczę innych, jak to robić"], ["what I do", "business", "goal", "I'm building my own fleet of agents and teaching others how to do it"],
    ["zajęcie", "firma", "cel", "Konstantynopolitańczykowianeczka"], ["zajęcie", "firma", "cel", "Szef"]].map(([a, b, c, t]) => [e("zajecie", a, t), e("firma", b, t), e("cel", c, t)]);
  const dodatki = ["enigmalabz.com", "bardzo-dlugi-adres-sklepu-internetowego.example.com", "Kraków", "Excel", "@kometa.pizza"].map((t) => e("link", "", t, false));
  // powierzchnia tablicy i piksel rysunku: 1568×745 @2×, 1366×768, 1366×640, 1024×768, telefony 390 i 360
  for (const [w, h, waski, px] of [[268, 201, false, 2], [201, 212, false, 2], [201, 148, false, 2], [189, 128, false, 2], [130, 212, false, 2], [128, 86, true, 5 / 3], [191, 93, true, 1], [287, 111, true, 2 / 3], [287, 95, true, 2 / 3]]) for (const dotyk of [false, true]) for (const stale of zestawy)
    for (const lista of [[], stale.slice(0, 1), stale.slice(0, 2), stale, [...stale.slice(0, 1), ...dodatki], [...stale, ...dodatki.slice(0, 2)], [...stale, ...dodatki]]) {
      const p = plan("Aleksandra", lista, w, h, waski, { px, dotyk }), im = p.imie, gdzie = `${w}×${h} px ${px} „${stale[0].tekst.slice(0, 12)}” ${lista.length}`;
      const ramki = [[im.x + im.w / 2 - im.rx, im.y + im.h / 2 - im.ry, im.x + im.w / 2 + im.rx, im.y + im.h / 2 + im.ry], ...p.wezly.map((n) => [n.x, n.y, n.x + n.w, n.y + n.h]), ...(p.reszta && !waski ? [[p.resztaXY[0], p.resztaXY[1], p.resztaXY[0] + 24, p.resztaXY[1] + 12]] : [])];
      assert.strictEqual(p.wezly.length + p.reszta, lista.length);
      if (!waski && w > 180) for (const n of p.wezly) if (n.stala && n.rodzaj === "zajecie" && n.linie.length < 2) assert.ok(!n.linie[0].endsWith("…"), `${gdzie}: ucięte w jednym wierszu`);
      for (const [a, b, c, d] of ramki) assert.ok(a >= 0 && b >= 0 && c <= w - 2 && d <= h, `${gdzie}: ${[a, b, c, d]} poza tablicą`);
      ramki.forEach((r, i) => ramki.slice(0, i).forEach((q) => assert.ok(r[0] >= q[2] || q[0] >= r[2] || r[1] >= q[3] || q[1] >= r[3], `${gdzie}: ${r.map(Math.round)} na ${q.map(Math.round)}`)));
      for (const n of p.wezly) assert.ok(n.linie.length && n.linie.every((l) => l.replace("…", "").length > 1 || n.tekst.length < 3 || n.linie.length > 1), `${gdzie}: ${n.linie}`);
    }
  // nigdy samo krótkie słowo, gdy jest więcej: pokazuje tyle, ile się mieści
  assert.match(lamanie("I program computers", 60, 1, 10.5)[0], /^I \w{3,}.*…$/);
  assert.deepStrictEqual([...lamanie("Szef kuchni", 200, 2, 10.5)], ["Szef kuchni"]);
  assert.ok(lamanie("I Konstantynopolitańczykowianeczka", 70, 2, 10.5)[0].length > 5);
  for (const [tekst, temat] of [["Piekę pizzę w Krakowie", "jedzenie"], ["Uczę się do matury", "nauka"], ["Robię zdjęcia ślubne", "aparat"], ["Księgowość dla firm", "pieniadze"], ["I run a bakery", "jedzenie"], ["cokolwiek", "kropka"]]) { assert.strictEqual(Poznanie.temat(tekst), temat, tekst); assert.ok(ikony[temat], temat); }
});

test("pokoje pokazu: wynik stoi, praca się rusza, nazwa firmy zawsze się mieści", () => {
  const { sala, zmiesc } = budynek("sala: budSala, zmiesc: budZmiesc");
  const obraz = (nr, p, t, nazwa = "Kometa") => [...sala(nr, p, t, true, { nazwa }).d].join();
  for (let nr = 0; nr < 4; nr++) {
    assert.ok(obraz(nr, 1, 100) === obraz(nr, 1, 987654), `pokój ${nr}: gotowy wynik mruga`);       // rysowany raz i trzymany w pamięci
    assert.strictEqual(new Set([-1, 0.1, 0.35, 0.6, 0.85, 1].map((p) => obraz(nr, p, 100))).size, 6, `pokój ${nr}: praca stoi`);
    for (const nazwa of ["", "Ола", "Przedsiębiorstwo Wielobranżowe Konstantynopolitańczykowianeczka"]) obraz(nr, 0.95, 5, nazwa);      // bez nazwy w kroju: zwykłe linie
  }
  assert.strictEqual(zmiesc("Pizzeria Kometa", 80).w, zmiesc("Kometa", 80).w);                      // samo słowo, które coś mówi
  for (const [nazwa, maks] of [["Ola", 80], ["Studio Ola", 80], ["Salon Loki Radom", 80], ["Kometa", 44]]) assert.ok(zmiesc(nazwa, maks).w <= maks, nazwa);
  assert.strictEqual(zmiesc("Ола", 80), null);
});

test("Poznanie.linkiPola i linki: pole firmy, opowieść i wcześniej zapisane, bez powtórek, najwyżej 6", () => {
  const pole = Poznanie.linkiPola("kometapizza.pl, @kometa.pizza\nKometapizza.pl i coś");
  eq(pole.map((l) => [l.rodzaj, l.wartosc]), [["strona", "kometapizza.pl"], ["instagram", "@kometa.pizza"], ["strona", "Kometapizza.pl"]]);
  eq(Poznanie.linki(pole, Poznanie.znaki("Jestem też na tiktok.com/@kometa w Krakowie")),
    [{ rodzaj: "strona", wartosc: "kometapizza.pl" }, { rodzaj: "instagram", wartosc: "@kometa.pizza" }, { rodzaj: "tiktok", wartosc: "@kometa" }]);
  eq(Poznanie.linki(Poznanie.linkiPola(Array.from({ length: 9 }, (_, i) => `s${i}.pl`).join(" "))).length, 6);
  eq(Poznanie.imie("  Kuba!  "), "Kuba");
  eq(Poznanie.imie("Ola\u0000\n Maria"), "Ola Maria");
});

test("Poznanie.znaki: z opowieści tylko to, co pewne (linki, konta, miejsca i narzędzia w odmianie)", () => {
  T.wymus = "pl";
  const z = (t) => Poznanie.znaki(t).map((x) => `${x.profil ? "profil" : x.rodzaj}:${x.wartosc}`);
  eq(z("Pizzeria w Krakowie, grafik w Excelu, plakaty w Canvie. Strona: kometapizza.pl, na TikToku @kometa.pizza"),
    ["miejsce:Kraków", "narzedzie:Excel", "narzedzie:Canva", "strona:kometapizza.pl", "tiktok:@kometa.pizza"]);
  eq(z("Mieszkam w Nowym Sączu, pracuję z Łodzi i Bielska-Białej, sprzedaję na Allegro"),
    ["miejsce:Nowy Sącz", "miejsce:Łódź", "miejsce:Bielsko-Biała", "narzedzie:Allegro"]);
  eq(z("Piszcie do mnie: @ola_gra"), ["profil:@ola_gra"]);                      // bez nazwy serwisu nie zgadujemy
  eq(z("Kraków, Krakowa, w Krakowie"), ["miejsce:Kraków"]);
  // zwykłe słowa, sklejone zdania, adresy e-mail i nazwy w adresach to nie są znaki
  eq(z("I excel at notion, gram allegro i adagio. Tych rzeczy nie lubię, piła leży w szopie."), []);
  eq(z("Byłem w domu.Potem poszedłem np.do kina, mail: kontakt@kometa.pl"), []);
  eq(z("Mam sklep na mojkrakow.pl i discordowy kanał"), ["strona:mojkrakow.pl"]);
  eq(z("https://moja-strona.studio/oferta."), ["strona:moja-strona.studio/oferta"]);
  eq(z(""), []);
  T.wymus = "en";
  eq(z("I live in Warsaw and use Google Sheets"), ["miejsce:Warsaw", "narzedzie:Google Sheets"]);
  T.wymus = "pl";
  const dlugi = "Pracuję w Krakowie i w Excelu. ".repeat(650), t0 = Date.now();
  eq(Poznanie.znaki(dlugi).length, 2);
  assert.ok(Date.now() - t0 < 250, `20 000 znaków: ${Date.now() - t0} ms`);      // liczone po każdej literze
});

test("Poznanie.wpisyPola i zajecie: nic, co ktoś wpisał, nie znika", () => {
  const w = (t) => Poznanie.wpisyPola(t).map((x) => x.wartosc);
  eq(w("Salon Loki Radom na Facebooku, instagram: loki_radom"), ["Salon Loki Radom na Facebooku", "instagram: loki_radom"]);
  eq(w("studio ola na insta"), ["studio ola na insta"]);
  eq(w("kometapizza.pl, mój insta @kometa.pizza"), []);                // same linki: wiszą już jako linki
  eq(w("kometapizza.pl ale nieaktualna"), ["kometapizza.pl ale nieaktualna"]);
  eq(w("instagram"), ["instagram"]);
  eq(w(" , ;"), []);
  eq(Poznanie.zajecie("mam salon", "Prowadzę firmę", true), "mam salon");
  eq(Poznanie.zajecie("piekę chleb", "Pracuję na etacie", false), "piekę chleb (Pracuję na etacie)");
  eq([Poznanie.zajecie("", "Uczę się", false), Poznanie.zajecie(" gram ", "", false), Poznanie.zajecie("", "", false)], ["Uczę się", "gram", ""]);
});

test("Poznanie.dopisz: początek zdania w nowym akapicie, bez pustych linii na początku", () => {
  eq(Poznanie.dopisz("", "Na co dzień"), "Na co dzień ");
  eq(Poznanie.dopisz("Mam psa.\n", "Na co dzień"), "Mam psa.\n\nNa co dzień ");
});

test("kwestiaPoznania: stała kwestia na każdy krok, tekst w obu językach, bez wstawek (gotowe nagrania)", () => {
  eq([kwestiaPoznania("witaj", {}), kwestiaPoznania("pokaz", {})], [null, null]);                       // w pokazie mówi każdy pokój osobno
  eq(["imie", "zajecie", "firma", "cel", "historia", "mozg"].map((k) => kwestiaPoznania(k, {})), ["imie", "zajecie", "firma", "cel", "historia", "mozg"]);
  eq(kwestiaPoznania("firma", { maFirme: true }), "firma_nazwa");
  eq([{ zapisane: true }, { model: true }, { model: true, start: true }, { start: true }].map((d) => kwestiaPoznania("mozg", d)), ["mozg_zapisane", "gotowe", "mam_mozg", "mam_mozg"]);
  for (const jezyk of ["pl", "en"]) {
    T.wymus = jezyk;
    for (const k of POZNANIE_MOWA) {
      const m = mowaPoznania(k);
      assert.ok(m.nagranie === k && !/^mowa\./.test(m.tekst) && !/[{}*]/.test(m.tekst), `${jezyk} ${k}: ${m.tekst}`);
    }
    // zwykłe słowa: bez poleceń i nazw od środka, bez formy męskiej albo żeńskiej („wkleiłeś”)
    for (const [k, t] of Object.entries(SLOWNIK[jezyk]))
      if (/^(poz|mowa)\./.test(k)) assert.ok(!/[—–]|Hermes|jarvo rutyny|\bacp\b|narzędzi floty|\bfleet\b|(?:łeś|łaś)(?![a-ząćęłńóśźż])/i.test(t), `${jezyk} ${k}: ${t}`);
    for (const k of ["model_sesja", "pierwsza", "pierwsza_zacznij", "pierwsza_nie"]) assert.ok(!/^gotowosc\./.test(T(`gotowosc.${k}`)), `${jezyk} gotowosc.${k}`);
  }
  T.wymus = "pl";
  // te same klucze w obu językach (pakiet „en” ich nie ma) i żaden użyty w pliku nie zostaje bez tekstu
  const klucze = (j) => Object.keys(SLOWNIK[j]).filter((k) => /^(poz|mowa|glos)\./.test(k)).sort();
  eq(klucze("pl"), klucze("en"));
  const plik = fs.readFileSync(path.join(SRC, "37-poznajmy.js"), "utf8");
  for (const [, k] of plik.matchAll(/T\("(poz\.[\w.]+)"/g)) assert.ok(SLOWNIK.pl[k] !== undefined, k);
});

test("szkic i „Dokończę później” innej instalacji pod tym samym adresem się nie liczą", () => {
  const nowy = { profil_wlasciciela: false }, ma = { profil_wlasciciela: true };
  M.Instalacja.id = "aaaa";
  M.Pamiec.daj(M.POZNANIE_SZKIC, { imie: "Ola", krok: "pokaz", instalacja: "aaaa" });
  assert.strictEqual(M.szkicPoznania().imie, "Ola");
  assert.strictEqual(M.poznanieOtwarte(ma), true);              // odświeżenie w pokazie: profil jest, spotkanie trwa
  M.Instalacja.id = "bbbb";
  assert.strictEqual(M.szkicPoznania(), null);
  assert.strictEqual(M.poznanieOtwarte(ma), false);
  M.Pamiec.daj(M.POZNANIE_POMINIETE, "aaaa");
  assert.strictEqual(M.poznanieOtwarte(nowy), true);
  M.Instalacja.id = "aaaa";
  assert.strictEqual(M.poznanieOtwarte(nowy), false);
  assert.strictEqual(M.poznanieOtwarte(ma), false);
  M.Pamiec.daj(M.POZNANIE_POMINIETE, true);                     // zapis wersji 295
  M.Instalacja.id = "bbbb";
  assert.strictEqual(M.poznanieOtwarte(nowy), false);
  pamiec.clear();
  M.Instalacja.id = "";
});

test("model lokalny jest gotowy dopiero po końcu pracy w tle, krok jest ten sam co numer na wspólnej liście", () => {
  const wynik = { model: "Qwen", domyslny: true };
  assert.strictEqual(M.mozgLokalnyGotowy({ etap: "gotowe", trwa: true, wynik: null }, true), false);      // rutyny jeszcze się włączają
  assert.strictEqual(M.mozgLokalnyGotowy({ etap: "gotowe", trwa: false, wynik }, false), true);
  assert.strictEqual(M.mozgLokalnyGotowy({ etap: "gotowe", trwa: false, wynik: { ...wynik, domyslny: false } }, false), false);
  assert.strictEqual(M.mozgLokalnyGotowy({ etap: "gotowe", trwa: false, wynik: { ...wynik, domyslny: false } }, true), true);
  eq(["start", "silnik", "model", "uruchamianie", "podpinanie"].map((etap) => M.krokModelu({ etap, trwa: true })), [0, 0, 1, 2, 3]);
  eq([M.krokModelu(null), M.krokModelu({ etap: "gotowe", trwa: true }), M.krokModelu({ etap: "gotowe", trwa: false })], [0, 3, 4]);
  // pasek w Ustawieniach liczy krok tak samo
  const ust = vm.createContext({ React: {}, Zasoby: { daj() {} }, html: (s, ...v) => ({ s: s.join("|"), v }), cx: (...k) => k.join(" "), isPL: () => true, L: (pl) => pl,
    useRef: (v) => ({ current: v }), useState: () => [], useEffect() {}, Ikona: null, Spinner: null, Date, Math, Number, String });
  vm.runInContext(`${czytaj("18-kroki-modelu.js")}${czytaj("33-model-lokalny.js")}\n;globalThis.Pasek = PasekPostepu;`, ust, { filename: "33-model-lokalny.js" });
  const kroki = (x, out = []) => { if (Array.isArray(x)) x.forEach((y) => kroki(y, out)); else if (x && x.s) { if (x.s.includes("data-stan=")) out.push([x.v[2], x.v[3]]); kroki(x.v, out); } return out; };
  for (const etap of ["start", ...M.KROKI_MODELU, "gotowe"]) {
    const inst = { etap, trwa: true, procent: 50 };
    eq(kroki(ust.Pasek({ inst })), M.KROKI_MODELU.map((k, i) => [k, i < M.krokModelu(inst) ? "gotowy" : i === M.krokModelu(inst) ? "trwa" : "czeka"]), etap);
  }
  assert.strictEqual(M.mozgLokalnyPredkosc(25000000), "25,0 MB/s");
  assert.strictEqual(M.mozgLokalnyEta(45), "zostało ok. 45 s");
  assert.strictEqual(M.mozgLokalnyJednoZdanie("Błąd sieci \u2014 sprawdź połączenie. Więcej."), "Błąd sieci: sprawdź połączenie.");
});

test("głos: nagranie z dysku, po jego błędzie lektor, bez lektora głos przeglądarki, przy wyciszeniu nic", () => {
  const uruchom = ({ spis = {}, lektor = true, nagranieDziala = true, cisza = false }) => {
    const w = [], bufor = () => Promise.resolve(new ArrayBuffer(0));
    const ctx = vm.createContext({
      React: { useSyncExternalStore: (_s, g) => g() }, navigator: { userActivation: { hasBeenActive: false } },
      window: { OfflineAudioContext: class { decodeAudioData() { return Promise.resolve({ sampleRate: 24000, getChannelData: () => [0, 0, 1] }); } },
        speechSynthesis: { cancel() {}, getVoices: () => [], speak: (u) => w.push(["przegladarka", u.text]) }, SpeechSynthesisUtterance: function U(t) { this.text = t; } },
      SpeechSynthesisUtterance: function U(t) { this.text = t; }, Pamiec: { wez: () => (cisza ? { cisza: true } : null), daj() {} }, sklep: { stan: () => ({ funkcje: { glos: lektor } }) },
      api: { nagrania: () => { w.push(["spis"]); return spis === null ? Promise.reject(new Error("sieć")) : Promise.resolve(spis); },
        nagranie: (j, k, s) => { w.push(["nagranie", j, k, s]); return nagranieDziala ? bufor() : Promise.reject(new Error("HTTP 404")); },
        glos: (c) => { w.push(["glos", c.tekst, c.jezyk]); return bufor(); }, glosPrzygotuj: (c) => { w.push(["wsad", c.teksty.length]); return Promise.resolve({}); } },
      isPL: () => true, T: (k) => k, Set, Map, Array, Promise, String, Object, Math, Date, Error, setTimeout,
    });
    vm.runInContext(`${czytaj("36-glos.js")}\n;globalThis.GL = Glos;`, ctx, { filename: "36-glos.js" });
    return [ctx.GL, w];
  };
  const imie = { nagranie: "imie", tekst: "Cześć." }, cel = { nagranie: "cel", tekst: "Co najważniejsze?" }, spis = { pl: { imie: "0a1b" }, en: { cel: "2c3d" } };
  const chwila = () => new Promise((r) => setTimeout(r, 5));
  ASYNC.push((async () => {
    const [g, w] = uruchom({ spis });
    g.przygotuj([imie, cel]);
    g.powiedz(imie);
    await chwila();
    g.powiedz(imie);                                                   // drugi raz z pamięci karty
    g.powiedz(cel);                                                    // nagranie jest tylko po angielsku
    await chwila();
    eq(w.map((z) => z.join(" ")).sort(), ["glos Co najważniejsze? pl", "nagranie pl imie 0a1b", "spis", "wsad 1"]);
    const [z, wZ] = uruchom({ spis, nagranieDziala: false });
    z.powiedz(imie);
    await chwila();
    eq(wZ, [["spis"], ["nagranie", "pl", "imie", "0a1b"], ["glos", "Cześć.", "pl"]]);
    const [b, wB] = uruchom({ spis: null, lektor: false });
    b.powiedz(imie);
    await chwila();
    eq(wB, [["spis"], ["przegladarka", "Cześć."]]);
    const [c, wC] = uruchom({ spis, cisza: true });
    c.przygotuj([imie]);
    c.powiedz(imie);
    await chwila();
    eq(wC, []);
    const [d, wD] = uruchom({ spis: {} });                             // 14 kwestii: dwa wsady, bo serwer bierze najwyżej 12
    d.przygotuj(POZNANIE_MOWA.map(mowaPoznania));
    await chwila();
    eq(wD, [["spis"], ["wsad", 12], ["wsad", 2]]);
  })());
});

Promise.all(ASYNC).then(() => console.log(`ok ${ile}`), (e) => { console.error(e.stack); process.exit(1); });
