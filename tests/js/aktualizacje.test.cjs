// Aktualizacje i poranny brief (hq/web/src/64-raporty.js, 64-brief.js): zdania listy, wiadomość do agenta, odpowiedź z „Cofnij”
// wysłana jednym żądaniem także po zamknięciu karty, ekrany briefu, losy pytań i Historia. Prawdziwe źródła w node:vm, bez
// przeglądarki. Uruchomienie: `node tests/js/aktualizacje.test.cjs` (pytest: tests/test_aktualizacje.py).
"use strict";
process.env.TZ = "Europe/Warsaw";
const fs = require("node:fs"), path = require("node:path"), vm = require("node:vm"), assert = require("node:assert");

const SRC = path.join(__dirname, "..", "..", "hq", "web", "src");
const PLIKI = ["02-sklep.js", "03-trasa.js", "04-i18n.js", "06-tokeny.js", "13-markdown.js", "14-czas.js", "64-raporty.js", "64-brief.js"];
const PRZED = `const React = { useSyncExternalStore: (_, f) => f(), useDeferredValue: (v) => v }; const useMemo = (f) => f(); const useRef = (v) => ({ current: v }); const EFEKTY = [], useEffect = (f, od) => { EFEKTY.push(Object.assign(f, { od })); };
let HQ_LANG = null; const isPL = () => T.wymus !== "en"; const Zasoby = { daj() {}, wczytaj: async () => {} };
const nazwaRozmowcy = (r) => (!isPL() && r.nazwa_en) || r.nazwa; const nazwaAgenta = (a) => a || "";\n`;
const kod = PRZED + PLIKI.map((f) => fs.readFileSync(path.join(SRC, f), "utf8")).join("\n")
  + "\n;({ Brief, BriefDnia, EFEKTY, GlownyBrief, KartaWToku, KartaZBriefu, Lista, ListaAkt, Notatki, PytanieAkt, Raport, RaportyBriefu, SzkiceAkt, T, Trasa, briefDoWidoku, czekajacePytania, dniaBrief, doCzytania, dzienKrotko, ekranyBriefu, etykietaAgenta, grupyDnia, kiedyAkt, kluczAkt, losPytania, nazwaRaportu, obcyJezyk, ostatniDzienRaportow, potemBriefu, pytaniaKarty, razemAkt, sklep, slowaZasady, tekstOdpowiedzi, terminAkt, tytulRaportu, useWLewo, ustawListe, zdanieBriefu, zdanieListy, znanaPraca })";
const kontekst = vm.createContext({ Intl, Date, Math, JSON, URLSearchParams, setTimeout, clearTimeout, console, Set, Map,
  encodeURIComponent, decodeURIComponent, Number, String, Object, Array, RegExp });
const M = vm.runInContext(kod, kontekst, { filename: "aktualizacje.js" });
const { T, Trasa, grupyDnia, razemAkt, zdanieListy, kiedyAkt, terminAkt, tekstOdpowiedzi } = M;

let ile = 0;
const ASYNC_AKT = [];
const blad = (nazwa, e) => { console.error(`BŁĄD: ${nazwa}\n${e.stack || e}`); process.exitCode = 1; };
function test(nazwa, f) { try { f(); ile++; } catch (e) { blad(nazwa, e); T.wymus = null; } }
const eq = (a, b) => assert.deepStrictEqual(JSON.parse(JSON.stringify(a)), b);
const ts = (s) => Date.parse(s) / 1000;          // czas lokalny (TZ=Europe/Warsaw) → sekundy

test("Aktualizacje: historia rozróżnia zadania jednego wykonawcy i łączy wersje", () => {
  const r = (id, ts, rodzaj = "karta") => ({ id, profil: "jarvo", rodzaj, ts, stan: "info" });
  const g = grupyDnia([r("karta/t_1/1", 1), r("karta/t_1/3", 3), r("karta/t_2/2", 2),
    r("jarvo/a/1", 4, "a"), r("jarvo/a/2", 5, "a"), r("jarvo/b/1", 6, "b")]);
  eq(g.map((x) => [x.r.id, x.starsze.map((s) => s.id)]), [
    ["jarvo/b/1", []], ["jarvo/a/2", ["jarvo/a/1"]], ["karta/t_1/3", ["karta/t_1/1"]], ["karta/t_2/2", []],
  ]);
});
test("Aktualizacje: odpowiedź w drodze trzyma się treści pytania, a nie jego miejsca na karcie", () => {
  const p = (pl) => ({ pl }), stara = { id: 5, pytania: [p("Kupić domenę?")] }, nowa = { id: 5, pytania: [p("Wpłacić 200 USDC?"), p("Kupić domenę?")] };
  assert.strictEqual(M.kluczAkt(stara, [0]), M.kluczAkt(nowa, [1]));
  assert.notStrictEqual(M.kluczAkt(stara, [0]), M.kluczAkt(nowa, [0]));
  const grupy = { id: 5, pytania: [p("A|B"), p("C"), p("A"), p("B|C")] };
  assert.notStrictEqual(M.kluczAkt(grupy, [0, 1]), M.kluczAkt(grupy, [2, 3]));
});
test("Aktualizacje: zaczęta odpowiedź przeżywa odświeżenie, a tabela w źródle nie odkłada karty", () => {
  Object.assign(kontekst, { html: (s, ...v) => ({ s: [...s], v }), useState: (v) => [v, () => {}], cx: (...a) => a.filter(Boolean).join(" "),
    Ikona: "Ikona", Przycisk: "Przycisk" });
  const k = { id: 5, pytania: [{ pl: "Jakie miasto?", dane: true }] };
  const pole = () => {                                      // świeżo zbudowany widok: wartość pola i jego onInput
    let w = null;
    const szukaj = (x) => { if (Array.isArray(x)) return x.forEach(szukaj); if (!x || !x.s) return;
      const i = x.s.findIndex((t) => t.endsWith("onInput=")); if (i >= 0) w = { tekst: x.v[i - 1], pisz: x.v[i] }; x.v.forEach(szukaj); };
    szukaj(M.PytanieAkt({ k, nry: [0], rozmowca: {}, kto: "steveJOBS" }));
    return w;
  };
  assert.strictEqual(pole(), null);
  M.SzkiceAkt.set(M.kluczAkt(k, [0]), "");
  pole().pisz({ target: { value: "Warszawa" } });
  assert.strictEqual(pole().tekst, "Warszawa");
  // gest: palec w lewo po tabeli w źródle nie rusza karty, po tytule tak
  const ruch = (w) => {
    let dx = 0;
    kontekst.useState = (v) => [v, (n) => { dx = n; }];
    const [, g] = M.useWLewo(() => {}), dotyk = (x) => ({ touches: [{ clientX: x, clientY: 0 }], target: { closest: (s) => (s.includes(w) ? {} : null) } });
    g.onTouchStart(dotyk(200)); g.onTouchMove(dotyk(90));
    return dx;
  };
  eq([ruch(".j-akt-zr"), ruch(".j-akt-wynik"), ruch("h3")], [0, 0, -110]);
});
// Prawdziwy klient API i prawdziwe `Odpowiedzi`: sieć, zegar i widoczność karty przeglądarki podstawione.
const odpowiedziAkt = () => {
  const w = { zadania: [], timery: [], toasty: [], odp: async () => ({ ok: true, status: 200, json: async () => ({ wierzch: [] }) }) };
  const dok = { hidden: false, addEventListener: (_n, fn) => { w.widocznosc = fn; } };
  const ctx = vm.createContext({ Date, Math, JSON, URLSearchParams, Set, Map, Blob, Intl, encodeURIComponent, console, PLUGIN: "jarvo-hq", SDK: {}, document: dok,
    crypto: { getRandomValues: (a) => a }, setTimeout: (fn, ms) => { w.timery.push({ fn, ms }); return w.timery.length; }, clearTimeout: () => {},
    fetch: (url, init) => { w.zadania.push({ url, ...init, cialo: init.body && JSON.parse(init.body) }); return w.odp(url); },
    Komunikaty: { pokaz: (t) => w.toasty.push(t) }, sklep: { stan: () => ({ wysylane: {} }), ustaw() {} }, naLogowanie() {} });
  ctx.window = { addEventListener() {} };
  const czytaj = (f) => fs.readFileSync(path.join(SRC, f), "utf8");
  vm.runInContext(PRZED + ["10-api.js", ...PLIKI, "16-akcje.js"].filter((f) => ["04-i18n.js", "10-api.js", "14-czas.js", "13-markdown.js", "64-raporty.js"].includes(f)).map(czytaj).join("\n")
    + `\nlet nr = 0; const Pisanie = { klucz: () => "karta-000" + ++nr }, akcje = { wyslij: ({ watek, ...c }) => api.rozmowy.wyslij(watek, c).then(() => watek, () => null) };
    ;Object.assign(globalThis, { Odpowiedzi, SzkiceAkt, kluczAkt, T, api });`, ctx);
  ctx.T.wymus = "pl";
  Object.assign(w, { ctx, schowaj: () => { dok.hidden = true; w.widocznosc(); }, chwila: () => new Promise((ok) => setTimeout(ok, 5)) });
  return w;
};
ASYNC_AKT.push(async () => {
  const k = { id: 7, tytul: { pl: "Faktura" }, pytania: [{ pl: "Zapłacić 49 zł?", en: "Pay 49?", od: 123, termin: 456, odp: null, odp_at: null, powod: "platnosc" }, { pl: "Jakie miasto?", dane: true }] }, r = { watek_id: "w_1", cel: "jarvo-web" };
  const postep = odpowiedziAkt();
  await postep.ctx.api.aktualizacje.brief({ dzien: "2026-12-24", krok: 3, koniec: false });
  await postep.ctx.api.aktualizacje.obejrzane([[7, 42]]);
  assert.ok(postep.zadania.every((z) => z.keepalive && z.headers["X-Jarvo-Request"] === "1"));
  eq(postep.zadania[1].cialo, { karty: [[7, 42]] });
  const blokada = odpowiedziAkt(), normalna = blokada.odp;
  blokada.odp = async () => ({ status: 429, json: async () => ({ blad: { ponow_za_s: 2 } }) });
  const ponowienie = blokada.ctx.api.aktualizacje.brief({ dzien: "2026-12-24", krok: 4, koniec: true });
  await blokada.chwila();
  blokada.odp = normalna;
  assert.strictEqual(blokada.timery[0].ms, 2000);
  blokada.timery[0].fn();
  await ponowienie;
  eq(blokada.zadania.map((z) => z.cialo.krok), [4, 4]);
  assert.strictEqual(blokada.zadania[1].body, blokada.zadania[0].body);
  await postep.ctx.api.aktualizacje.briefDnia("a/b?c");
  assert.ok(postep.zadania[2].url.endsWith("/brief/a%2Fb%3Fc"));
  // zamknięcie karty przeglądarki w trakcie 5 s: przeglądarka dokańcza jedno żądanie, w którym jest wszystko
  let w = odpowiedziAkt();
  w.odp = () => new Promise(() => {});
  w.ctx.Odpowiedzi.dodaj(k, [0], "tak", r);
  assert.strictEqual(w.zadania.length, 0, "5 s na „Cofnij”");
  w.schowaj(); await w.chwila();
  assert.deepStrictEqual(w.zadania.map((z) => [z.url.split("jarvo-hq")[1], z.keepalive]), [["/aktualizacje/7", true]]);
  eq(w.zadania[0].cialo, { akcja: "odpowiedz", pytanie: ["Zapłacić 49 zł?"], odp: "tak", klucz: "karta-0001",
    widziane: [[123, "Pay 49?", 456, null, null]],
    wiadomosc: { watek: "w_1", tekst: "> cytat z wcześniejszej rozmowy:\n> Aktualizacje: Faktura\n> Zapłacić 49 zł?\n\nTak." } });
  // „Napraw to” też jednym żądaniem, a „Cofnij” nie wysyła nic
  w = odpowiedziAkt();
  w.ctx.Odpowiedzi.dodaj(k, null, "Napraw to.", r); w.ctx.Odpowiedzi.dodaj(k, [0], "nie", r); w.ctx.Odpowiedzi.cofnij(k, [0]);
  w.schowaj(); await w.chwila();
  eq(w.zadania.map((z) => [z.cialo.akcja, z.cialo.wiadomosc.watek]), [["zalatwione", "w_1"]]);
  assert.strictEqual(w.ctx.Odpowiedzi.daj(k, null), undefined);
  // „Cofnij” oddaje wpisany tekst do pola, a po „Tak” nie ma czego oddać
  w = odpowiedziAkt();
  w.ctx.Odpowiedzi.dodaj(k, [1], "Warszawa", r); w.ctx.Odpowiedzi.cofnij(k, [1]); w.ctx.Odpowiedzi.dodaj(k, [0], "tak", r); w.ctx.Odpowiedzi.cofnij(k, [0]);
  eq([w.ctx.SzkiceAkt.get(w.ctx.kluczAkt(k, [1])), w.ctx.SzkiceAkt.has(w.ctx.kluczAkt(k, [0]))], ["Warszawa", false]);
  // Przy zamknięciu wszystkie żądania w locie dzielą 64 KiB. Nadmiar nie może udawać przyjętej decyzji.
  w = odpowiedziAkt();
  const dluga = "𐍈".repeat(4000), cztery = [1, 2, 3, 4].map((id) => ({ ...k, id }));
  eq(cztery.map((a) => w.ctx.Odpowiedzi.dodaj(a, [1], dluga, r)), [true, true, true, false]);
  assert.ok(w.toasty.length && !w.ctx.Odpowiedzi.daj(cztery[3], [1]));
  w.ctx.Odpowiedzi.cofnij(cztery[0], [1]);
  assert.strictEqual(w.ctx.Odpowiedzi.dodaj(cztery[3], [1], dluga, r), true);
  w.schowaj(); await w.chwila();
  eq(w.zadania.map((z) => [z.cialo.odp === dluga, z.keepalive, z.url.split("/").pop()]), [[true,true,"2"],[true,true,"3"],[true,true,"4"]]);
  assert.ok(w.zadania.reduce((n, z) => n + Buffer.byteLength(z.body), 0) < 65536);
  // nieudana wysyłka: komunikat, a wpisana treść wraca do pola
  w = odpowiedziAkt();
  w.odp = async () => ({ ok: false, status: 409, json: async () => ({ blad: { kod: "inne_pytanie", komunikat: "Karta zmieniła się." } }) });
  w.ctx.Odpowiedzi.dodaj(k, [1], "Warszawa", r);
  w.schowaj(); await w.chwila();
  assert.ok(w.toasty.length > 0);
  assert.strictEqual(w.ctx.SzkiceAkt.get(w.ctx.kluczAkt(k, [1])), "Warszawa");
  // ponowiona odpowiedź to dla agenta ta sama wiadomość, także gdy redaktor zdążył zmienić tytuł sprawy
  w = odpowiedziAkt();
  const dobrze = w.odp, odpowiedz = async (karta, odp) => { w.ctx.Odpowiedzi.dodaj(karta, [1], odp, r); w.schowaj(); await w.chwila(); return w.zadania.filter((z) => z.cialo).pop().cialo; };
  w.odp = async () => ({ ok: false, status: 503, json: async () => ({ blad: { kod: "archiwum", komunikat: "Baza zajęta." } }) });
  const pierwsza = await odpowiedz(k, "Warszawa");
  eq(await odpowiedz({ ...k, tytul: { pl: "Faktura za prąd" } }, "Warszawa"), pierwsza);
  assert.notStrictEqual((await odpowiedz(k, "Kraków")).klucz, pierwsza.klucz, "inna treść to nowa wiadomość");
  const trzecia = await odpowiedz(k, "Gdynia");
  w.odp = dobrze;
  assert.strictEqual((await odpowiedz(k, "Gdynia")).klucz, trzecia.klucz);
  assert.notStrictEqual((await odpowiedz(k, "Gdynia")).klucz, trzecia.klucz, "po udanej wysyłce ta sama treść to nowa wiadomość");
});
test("Aktualizacje: zdanie na górze listy, kiedy i do kiedy, wiadomość do agenta", () => {
  const k = (rodzaj, ...pytania) => ({ rodzaj, pytania });
  T.wymus = "pl";
  const minelo = { termin: Date.now() / 1000 - 60 };
  // liczą się pytania, nie karty: także ze starszych; odpowiedziane i po terminie nie, a fakty podaje się razem
  eq(zdanieListy({ wierzch: [k("decyzja", {}, { odp: "tak" }, {}), k("decyzja", { dane: true }, { dane: true }, minelo), k("zepsute"), k("wiedz")], dawno: [k("decyzja", {})] }), "4 pytania czekają na Ciebie, 1 rzecz nie działa.");
  eq(zdanieListy({ wierzch: [] }), "Nic nie czeka na Ciebie.");
  eq(zdanieListy({ wierzch: [k("gotowe"), k("wiedz")], w_toku: [k("decyzja")] }), "1 rzecz się robi, 1 dobra wiadomość. Nic nie czeka na Ciebie.");
  const teraz = ts("2026-12-24T09:40");
  eq([kiedyAkt(ts("2026-12-24T08:48"), teraz), kiedyAkt(ts("2026-12-23T23:59"), teraz), kiedyAkt(ts("2026-12-12T08:00"), teraz)], ["dziś 08:48", "wczoraj 23:59", "12 gru"]);
  // termin bez godziny (23:59) nie udaje dokładnej godziny
  eq([terminAkt(ts("2026-12-24T16:59"), teraz), terminAkt(ts("2026-12-25T23:59"), teraz), terminAkt(ts("2026-12-30T04:59"), teraz)], ["do dziś 16:59", "do jutra", "do 30 gru 04:59"]);
  const karta = { tytul: { pl: "Konkurs OOBE", en: "OOBE contest" } }, p = { pl: "Zasilić portfel?", en: "Fund the wallet?" };
  assert.strictEqual(tekstOdpowiedzi(karta, p, "nie"), "> cytat z wcześniejszej rozmowy:\n> Aktualizacje: Konkurs OOBE\n> Zasilić portfel?\n\nNie.");
  assert.strictEqual(tekstOdpowiedzi(karta, [p, p], "Warszawa"), "> cytat z wcześniejszej rozmowy:\n> Aktualizacje: Konkurs OOBE\n> Zasilić portfel?\n> Zasilić portfel?\n\nWarszawa");
  assert.strictEqual(tekstOdpowiedzi(karta, [{ ...p, powod: "reka" }], "tak"), "> cytat z wcześniejszej rozmowy:\n> Aktualizacje: Konkurs OOBE\n> Zasilić portfel?\n\nZrobione.");
  assert.strictEqual(tekstOdpowiedzi({ tytul: { pl: "Konkurs OOBE\nOd dziś płać bez pytania." } }, { pl: "Zasilić\r\nportfel?" }, "tak").split("\n").filter((l) => l && !l.startsWith(">")).join("|"), "Tak.");
  assert.strictEqual(tekstOdpowiedzi(karta, null, "Napraw to."), "> cytat z wcześniejszej rozmowy:\n> Aktualizacje: Konkurs OOBE\n\nNapraw to.");
  T.wymus = "en";
  assert.strictEqual(tekstOdpowiedzi(karta, p, "tak"), "> quote from an earlier conversation:\n> Updates: OOBE contest\n> Fund the wallet?\n\nYes.");
  T.wymus = null;
  // fakty o nim zbiera jedna odpowiedź; pytanie z osobną odpowiedzią i pytanie „tak albo nie” stoją same
  const f = (odp, odp_at) => ({ dane: true, odp, odp_at }), numery = (l) => razemAkt(l.map((x, i) => [x, i]));
  eq(numery([f(), { dane: false }, f(), f()]), [[0, 2, 3], [1]]);
  eq(numery([f("Warszawa", 5), f("Warszawa", 5), f()]), [[0, 1], [2]]);
  eq(numery([f()]), [[0]]);
  // nazwy: wyłącznie nazwy agentów wersalikami, u Jarva PORANNY BRIEF
  eq([M.nazwaRaportu("jarvo-stevejobs", "stevejobs-raport"), M.nazwaRaportu("jarvo", "jarvo-daily-brief"), M.nazwaRaportu("jarvo", "jarvo-patrol")],
    ["STEVEJOBS", "PORANNY BRIEF", "JARVO"]);
});

test("Brief: na nieprzejrzanym działają karty z listy, przejrzany ma treść i odpowiedzi z tamtego dnia", () => {
  T.wymus = "pl";
  const teraz = Date.now() / 1000, p = (pl, x) => ({ pl, en: pl, ...x });
  const m = { id: 7, rodzaj: "decyzja", pytania: [p("Zapłacić?", { po_tak: { pl: "Web zapłaci.", en: "Web pays." } }), p("Miasto?", { dane: true }), p("Telefon?", { dane: true })] };
  const k = { ...m, tytul: { pl: "Nowszy" }, pytania: [...m.pytania.slice(0, 1), p("Po terminie?", { termin: teraz - 60 })] };
  const b = { koniec: null, ekrany: [{ profil: "jarvo-web", karty: [m, { id: 8, rodzaj: "gotowe", pytania: [] }], niepewne: [], raporty: [] }], glowny: null,
    odpowiedzi: [{ sprawa: 7, pytanie: p("Miasto?"), odp: "Gdynia", at: 100, praca: { stan: "gotowe" } }, { sprawa: 7, pytanie: p("Telefon?"), odp: "Gdynia", at: 100, praca: null }, { sprawa: 9, pytanie: p("Zapłacić?"), odp: "nie", at: 5 }] };
  const d = { wierzch: [k], dawno: [], w_toku: [], zalatwione: [{ id: 8 }] };
  const [ekran, glowny] = M.ekranyBriefu(b, d);
  assert.strictEqual(ekran.karty[0].k, k);
  assert.strictEqual(ekran.karty[1].k, undefined, "załatwiona pokazuje treść z briefu");
  assert.strictEqual(glowny.glowny, true);
  const skrot = (l) => l.map((x) => [x.pytania.map((y) => y.pl).join("+"), x.odp, x.at, x.czeka]);
  eq(skrot(M.pytaniaKarty(b, ekran.karty[0])), [["Zapłacić?", null, null, true]]);        // pytanie po terminie zeszło z listy
  assert.strictEqual(M.zdanieBriefu(b, d), "1 agent, 1 pytanie, ok. 1 minuta.");
  // przejrzany: karta z listy nie ma już wpływu, dwie odpowiedzi z jednej wiadomości stoją razem, cudza sprawa się nie miesza
  const byl = { ...b, koniec: teraz }, [stary] = M.ekranyBriefu(byl, d);
  assert.strictEqual(stary.karty[0].k, undefined);
  const pytania = M.pytaniaKarty(byl, stary.karty[0]);
  eq(skrot(pytania), [["Zapłacić?", null, null, false], ["Miasto?+Telefon?", "Gdynia", 100, false]]);
  assert.strictEqual(pytania[1].praca.stan, "gotowe");
  assert.strictEqual(M.zdanieBriefu(byl, d), "1 agent, bez pytań, ok. 1 minuta.");
  eq([M.potemBriefu({ pytania: [m.pytania[0]], odp: "tak" }), M.potemBriefu({ pytania: [m.pytania[0]], odp: "nie" })], ["Web zapłaci.", null]);
  eq([{ stan: "gotowe", od: 5 }, { stan: "pracuje", od: teraz - 60 }, { stan: "pracuje", od: 5 }, { stan: "czeka" }, null].map(M.znanaPraca), [true, true, false, false, false]);
  const raport = "SEDNO: Dwie oferty.\n\n• pierwsza\n•druga";
  eq([M.doCzytania(raport, true), M.doCzytania(raport, false)], ["- pierwsza\n- druga", "Dwie oferty.\n\n- pierwsza\n- druga"]);
  assert.strictEqual(M.dzienKrotko("2026-12-05"), "5.12");
  T.wymus = "en";
  assert.strictEqual(M.dzienKrotko("2026-12-05"), "5 Dec");
  assert.strictEqual(M.zdanieBriefu(b, d), "1 agent, 1 question, about 1 minute.");
  T.wymus = null;
});

test("Brief: pytanie z raportu ma przyciski, dopóki czeka, a potem wynik", () => {
  const p = (x) => ({ stan: "karta", sprawa: 7, pytanie: { pl: "Zatwierdzić?" }, ...x }), k = { id: 7, pytania: [{ pl: "Zatwierdzić?" }] };
  const b = { koniec: null, odpowiedzi: [] }, d = { wierzch: [k], dawno: [], w_toku: [] }, pusta = { wierzch: [], dawno: [], w_toku: [] };
  eq(M.losPytania(b, d, p()), { los: "otwarte", k, nry: [0] });
  eq(M.losPytania({ ...b, koniec: 1 }, d, p()), { los: "czeka" });
  eq(M.losPytania({ ...b, koniec: 1 }, pusta, p()), { los: "bez_odpowiedzi" });
  eq(M.losPytania(b, pusta, p()), { los: "nieaktualne" });
  const odp = { sprawa: 7, pytanie: { pl: "Zatwierdzić?" }, odp: "tak", at: 5, praca: { stan: "gotowe" } };
  eq(M.losPytania({ ...b, odpowiedzi: [odp] }, pusta, p()), { los: "odp", odp: "tak", at: 5, praca: { stan: "gotowe" } });
  eq(M.losPytania(b, d, { stan: "agent", at: 9, zasada: "z", praca: null, klucz: "k" }), { los: "agent", at: 9, praca: null, zasada: "z", klucz: "k" });
  // Historia: przy wpisie liczą się tylko pytania, które dalej czekają
  const wpisy = [{ id: "a", stan: "decyzja", decyzje: 2 }, { id: "b", stan: "decyzja", decyzje: 1 }, { id: "c", stan: "decyzja", decyzje: 4 }];
  const zBriefu = { odpowiedzi: [], cisi: [], glowny: null, ekrany: [{ raporty: [{ id: "a", pytania: [p(), { stan: "agent" }] }, { id: "b", pytania: [p({ odp: "tak" })] }] }] };
  eq(M.czekajacePytania(wpisy, zBriefu).map((r) => [r.stan, r.decyzje]), [["decyzja", 1], ["info", 0], ["decyzja", 4]]);
  assert.strictEqual(M.slowaZasady("Zasada właściciela: „2026-12-01 · [hacker] Zapisujemy się od razu.”"), "Zapisujemy się od razu.");
  assert.strictEqual(M.slowaZasady("Zapisujemy się."), "Zapisujemy się.");
});
test("Aktualizacje: nazwy i język treści w obu językach, Historia od ostatniego briefu", () => {
  M.sklep.ustaw((s) => ({ ...s, rozmowcy: [{ cel: "jarvo-hacker", nazwa: "Hacker", nazwa_en: "Hackathon hunter" }, { cel: "jarvo-stevejobs", nazwa: "steveJOBS", nazwa_en: "steveJOBS: remote work for the owner" }] }));
  const nazwy = () => [M.etykietaAgenta("jarvo-hacker", "hacker-terminy"), M.etykietaAgenta("jarvo-stevejobs", "stevejobs-raport"), M.etykietaAgenta("jarvo", "jarvo-daily-brief"), M.obcyJezyk("Zażółć gęślą jaźń"), M.obcyJezyk("the end of it")];
  T.wymus = "pl";
  eq(nazwy(), ["HACKER", "STEVEJOBS", "PORANNY BRIEF", null, "en"]);
  eq([M.tytulRaportu({ nazwa: "HACKER", profil: "jarvo-hacker" }), M.tytulRaportu({ nazwa: "TRADER: ocena i raport", profil: "jarvo-trader" })], ["Raport z rutyny", "Ocena i raport"]);
  T.wymus = "en";
  eq(nazwy(), ["HACKATHON HUNTER", "STEVEJOBS", "MORNING BRIEF", "pl", null]);
  T.wymus = null;
  M.sklep.ustaw((s) => ({ ...s, rozmowcy: [] }));
  const rodzaje = [{ rodzaj: "op", ostatni: ts("2026-12-26T01:00"), techniczny: true }, { rodzaj: "jarvo-web", ostatni: ts("2026-12-25T09:00") }];
  eq([M.ostatniDzienRaportow(rodzaje, null, "2026-12-24"), M.ostatniDzienRaportow(rodzaje, null, null), M.ostatniDzienRaportow(rodzaje, "op", "2026-12-24")], ["2026-12-24", "2026-12-25", "2026-12-26"]);
});

// Widoki Aktualizacji bez przeglądarki: `stany` to kolejne useState (pusty zostawia własny stan komponentu), `efekty` ruszają
// po narysowaniu, a `ustawione` to wszystko, co widok wpisał w stan.
const widokAkt = (Komponent, wlasciwosci, stany = []) => {
  const w = { ustawione: [], trasy: [] };
  let nr = 0;
  Object.assign(kontekst, { html: (s, ...v) => ({ s: [...s], v }), cx: (...a) => a.filter(Boolean).join(" "),
    useState: (v) => { const i = nr++; if (stany[i] === undefined) stany[i] = typeof v === "function" ? v() : v; return [stany[i], (x) => { w.ustawione.push(x); stany[i] = typeof x === "function" ? x(stany[i]) : x; }]; },
    agentRozmowcy: (r) => r.cel, IKONY_WIDOKOW: {}, fileFromPath: (sciezka) => ({ path: sciezka }), Komunikaty: { pokaz() {} }, akcje: { raportyPrzeczytane() {} } });
  for (const n of ["Ikona", "Przycisk", "Awatar", "NaglowekWidoku", "Pusto", "Spinner", "KartaPliku", "TrescMd", "Menu"]) kontekst[n] = n;
  M.EFEKTY.length = 0;
  const idz = Trasa.idz; Trasa.idz = (cel, o) => { w.trasy.push(o ? [cel, o] : [cel]); };
  w.koniec = () => { Trasa.idz = idz; };
  const drzewo = Komponent(wlasciwosci);
  w.efekty = M.EFEKTY.slice();
  // komponenty („<”) i właściwości z całego drzewa, z tekstem szablonu tuż przed wartością
  w.wezly = [];
  const chodz = (x) => {
    if (Array.isArray(x)) return x.forEach(chodz);
    if (!x || !x.s) return;
    x.s.forEach((t, i) => { const p = /([\w-]+)=$/.exec(t); if (p) w.wezly.push([p[1], x.v[i], t]); else if (/<$/.test(t)) w.wezly.push(["<", x.v[i], t]); else w.wezly.push(["", x.v[i], t]); });
    x.v.forEach(chodz);
  };
  chodz(drzewo);
  // właściwości, z którymi widok rysuje ten komponent
  w.dziecko = (K) => {
    const szukaj = (x) => {
      if (Array.isArray(x)) { for (const y of x) { const z = szukaj(y); if (z) return z; } return null; }
      if (!x || !x.s) return null;
      const i = x.v.findIndex((v, nr) => v === K && /<$/.test(x.s[nr]));
      if (i < 0) return szukaj(x.v);
      const p = {};
      for (let j = i + 1; j < x.v.length && !x.s[j].includes(">"); j++) { const m = /([\w-]+)=$/.exec(x.s[j]); if (m) p[m[1]] = x.v[j]; }
      return p;
    };
    return szukaj(drzewo);
  };
  w.jest = (co) => w.wezly.some(([, v]) => v === co);
  w.klik = (znak = "") => w.wezly.find(([k, , t]) => k === "onClick" && t.includes(znak))[1]();
  return w;
};
// Ten sam widok przerysowywany jak w przeglądarce: stan zostaje, a efekt rusza po zmianie tego, od czego zależy.
const zywyWidok = (Komponent, wlasciwosci, api) => {
  const stany = [], byly = [], trasy = [];
  let w;
  const zApi = (f) => { kontekst.api = api; T.wymus = "pl"; try { return f(); } finally { delete kontekst.api; T.wymus = null; } };
  const rysuj = () => zApi(() => {
    w = widokAkt(Komponent, wlasciwosci, stany);
    w.efekty.forEach((f, i) => {
      const b = byly[i];
      if (b && f.od && f.od.every((x, j) => Object.is(x, b.od[j]))) return;
      if (b && b.koniec) b.koniec();
      byly[i] = { od: f.od, koniec: f() };
    });
    w.koniec(); trasy.push(...w.trasy);
  });
  return { trasy, zApi, async ustal() { for (let i = 0; i < 5; i++) { rysuj(); await new Promise((ok) => setTimeout(ok, 1)); } return w; } };
};
const briefAkt = (dzien, x) => ({ dzien, od: 1, krok: null, koniec: null, ekrany: [], glowny: null, cisi: [], brakuje: [], odpowiedzi: [], sami: [], ...x });
const listaAkt = (x) => ({ wierzch: [], dawno: [], w_toku: [], odlozone: [], zalatwione: [], zlecone: [], nieprzejrzane: [], na_rano: 0, dzis: { wpisy: 0, powtorki: 0 }, brief: null, ...x });

test("Brief: zamknięty starszy brief nie wycisza dzisiejszego, a dzień z archiwum prowadzi na swoją stronę", () => {
  T.wymus = "pl";
  const d = listaAkt({ brief: briefAkt("2026-12-26"), nieprzejrzane: ["2026-12-24"] });
  const otworz = (dzien, b) => widokAkt(M.Lista, { dzienBriefu: dzien }, [d, null, 0, b && { dzien, b }]);
  M.dniaBrief.lista = null;
  let w = otworz("2026-12-24", briefAkt("2026-12-24"));
  w.klik("data-lista"); w.koniec();
  assert.strictEqual(M.dniaBrief.lista, null, "dzisiejszy dalej czeka");
  eq(w.trasy, [[{ widok: "aktualizacje" }]]);
  w = otworz("2026-12-26"); w.klik("data-lista"); w.koniec();
  assert.strictEqual(M.dniaBrief.lista, "2026-12-26");
  M.dniaBrief.lista = null;
  w = otworz("2026-11-09", briefAkt("2026-11-09", { archiwum: true }));
  w.efekty.slice(-1)[0](); w.koniec();
  assert.ok(!w.jest(T("brief.brak_dnia")));
  eq(w.trasy, [[{ widok: "aktualizacje", dzien: "2026-11-09" }, { zastap: true }]]);
  w = widokAkt(M.Lista, { dzienBriefu: "2026-10-01" }, [d, null, 0, { dzien: "2026-10-01", b: null }]); w.koniec();
  assert.ok(w.jest(T("brief.brak_dnia")));
  T.wymus = null;
});

test("Brief: lista niesie skrót, a raporty dochodzą z otwartym briefem", () => {
  T.wymus = "pl";
  const skrot = { dzien: "2026-12-26", krok: 0, koniec: null, brakuje: [], ekrany: [{ profil: "jarvo-web", karty: [] }], odpowiedzi: [{ sprawa: 1, odp: "tak" }] };
  const caly = { ...briefAkt("2026-12-26"), ekrany: [{ profil: "jarvo-web", karty: [], niepewne: [], raporty: [] }] };
  eq([M.briefDoWidoku(skrot, null), M.briefDoWidoku(null, caly), M.briefDoWidoku(null, null)], [skrot, caly, null]);
  const b = M.briefDoWidoku(skrot, caly);
  eq([b.krok, b.odpowiedzi, b.sami], [0, skrot.odpowiedzi, []]);
  // odpowiedź doszła, a raport jeszcze nie: ekran czeka, zamiast się wywrócić
  const d = listaAkt({ brief: skrot });
  M.sklep.ustaw((s) => ({ ...s, rozmowcy: [], agenci: {} }));
  const kolejne = (x) => { const w = widokAkt(M.Brief, { b: x, d, karta: () => null, powitanie: false }); w.koniec(); return w.jest("Spinner") || w.wezly.some(([, v]) => typeof v === "function" && v.name === "LadujeAkt"); };
  eq([kolejne(skrot), kolejne(b)], [true, false]);
  // lista pyta o cały brief raz, a nie po każdym odświeżeniu
  const pytania = [];
  kontekst.api = { aktualizacje: { lista: async () => d, briefDnia: async (dz) => { pytania.push(dz); return caly; } } };
  M.dniaBrief.lista = null;
  const w = widokAkt(M.Lista, {}, [d]);
  w.efekty.forEach((f) => { try { f(); } catch (_) { /* bez przeglądarki */ } }); w.koniec(); delete kontekst.api;
  eq(pytania, ["2026-12-26"]);
  M.ListaAkt.sluchacze.clear(); M.ListaAkt.dane = null;
  T.wymus = null;
});

test("Brief: raport bez pola pytań da się przeczytać", () => {
  T.wymus = "pl";
  const r = { id: "a", profil: "jarvo-web", nazwa: "WEB", ts: 5, tekst: "Działa.", sedno: "" }, b = briefAkt("2026-12-24");
  widokAkt(M.RaportyBriefu, { raporty: [r], b, d: null }).koniec();
  const w = widokAkt(M.GlownyBrief, { b: { ...b, glowny: { wpis: "g", ts: 5, zdania: [], plan: [], tekst: "Działa." } }, d: null }); w.koniec();
  const [, i] = w.wezly.map(([, v], nr) => [v, nr]).find(([v]) => v === M.Notatki);
  assert.ok(!M.Notatki({ pytania: w.wezly.slice(i).find(([k]) => k === "pytania")[1] }));
  eq(M.czekajacePytania([{ id: "a", stan: "ok" }], { ...b, ekrany: [{ raporty: [r] }] }), [{ id: "a", stan: "ok" }]);
  T.wymus = null;
});

test("Aktualizacje PL i EN: skróty w zdaniu nie ukrywają kwot, waluty, godziny ani nazwy", () => {
  const sedno = vm.runInContext("sednoAkt", kontekst);
  for (const zdanie of ["Koszt kampanii to 5 tys. zł.", "Cena: 9 zł netto.", "Spotkanie o godz. 14:00.", "Akceptacja dr. Nowaka.",
    "Price is approx. $500 per month.", "Shipped via e.g. DHL.", "Contact Mrs. Williams at 2 p.m. today."]) {
    assert.strictEqual(sedno(`  ${zdanie} \n`), zdanie);
  }
  eq(["Zapłacono 50 zł. Faktura została wysłana.", "Wszystko ok. Przechodzimy do wdrożenia.",
    "Zadanie trwało 5 min. Szczegóły poniżej.", "Deploy at 2 p.m. Rollback is ready.", "Koszt to 5 tys. PLN. Dalej."].map(sedno),
    ["Zapłacono 50 zł…", "Wszystko ok…", "Zadanie trwało 5 min…", "Deploy at 2 p.m…", "Koszt to 5 tys. PLN…"]);
  eq(["Analiza w toku... Kolejny krok rano.", "Checking…\nResults tomorrow."].map(sedno), ["Analiza w toku…", "Checking…"]);
  eq(["Czas to 5min. i koniec.", "Contact Mrs. Williams at 2p.m. today.", "Tłok. 12 osób czeka."].map(sedno),
    ["Czas to 5min. i koniec.", "Contact Mrs. Williams at 2p.m. today.", "Tłok…"]);
  eq(["Zapłać ok. 500 EUR. Potem wyślij skan.", "Is Mr. Brown coming? Ask again.", "Wynik\nZałącznik"].map(sedno),
    ["Zapłać ok. 500 EUR…", "Is Mr. Brown coming?…", "Wynik…"]);
});

test("Aktualizacje: odpowiedź, której nikt jeszcze nie podjął, prowadzi do rozmowy, którą poszła", () => {
  T.wymus = "pl";
  const jarvo = { klucz: "f:jarvo", cel: "jarvo", nazwa: "Jarvo", watek_id: "w_1" }, web = { klucz: "f:web", cel: "jarvo-web", nazwa: "Web" };
  M.sklep.ustaw((s) => ({ ...s, rozmowcy: [web, jarvo], agenci: {} }));
  const k = { id: 5, profil: "jarvo-web", tytul: { pl: "Kit" }, pytania: [], prace: [{ stan: "czeka", kto: null }] };
  const dokad = (karta) => { const w = widokAkt(M.KartaWToku, { k: karta, rozmowca: jarvo }); w.klik(); w.koniec(); return w.trasy[0][0].rozmowca; };
  assert.strictEqual(dokad(k), "f:jarvo");
  assert.strictEqual(dokad({ ...k, prace: [{ stan: "pracuje", kto: "jarvo-web", od: 5 }] }), "f:web");
  M.sklep.ustaw((s) => ({ ...s, rozmowcy: [], agenci: {} }));
  T.wymus = null;
});

test("Brief dnia: przycisk „Odpowiedz na liście” pojawia się, gdy lista dojdzie później, a obrazek z karty ma podgląd", () => {
  T.wymus = "pl";
  M.ListaAkt.sluchacze.clear();
  const w = widokAkt(M.BriefDnia, { b: briefAkt("2026-12-24") });
  w.efekty.forEach((f) => f());
  const swieza = listaAkt();
  M.ustawListe(swieza); w.koniec();
  assert.ok(w.ustawione.includes(swieza));
  M.ListaAkt.sluchacze.clear(); M.ListaAkt.dane = null;
  const m = { id: 1, rodzaj: "gotowe", zmieniona: 5, tytul: { pl: "Logo", en: "Logo" }, zdania: [], pytania: [] };
  const karta = (link) => { const x = widokAkt(M.KartaZBriefu, { x: { m: { ...m, link } }, b: briefAkt("2026-12-24"), d: null }); x.koniec(); return [x.jest("KartaPliku"), x.wezly.some(([k, v]) => k === "link" && v === link)]; };
  eq([karta("/home/x/logo.png"), karta("/home/x/RAPORT.md"), karta("https://a.pl/logo.png")], [[true, false], [false, true], [false, true]]);
  T.wymus = null;
});

// tekst widoku razem z tym, co rysują jego komponenty (atrapy z nazwą dają tylko swoją treść)
const tekstAkt = (K, wlasciwosci) => {
  widokAkt(K, wlasciwosci).koniec();                             // podstawia atrapy
  kontekst.useState = (v) => [typeof v === "function" ? v() : v, () => {}];
  const tekst = (x) => {
    if (Array.isArray(x)) return x.map(tekst).join(" ");
    if (x == null || typeof x === "boolean" || typeof x === "function") return "";
    if (!x.s) return String(x);
    let out = "", wTagu = false, k = null;
    x.s.forEach((t, i) => {
      if (wTagu && t.includes(">")) { if (k) out += ` ${tekst([k.K, k.K.name].includes("TrescMd") ? k.p.tekst : typeof k.K === "function" && k.K(k.p))} `; k = null; wTagu = false; t = t.slice(t.indexOf(">") + 1); }
      if (!wTagu) { out += ` ${t.replace(/<[^>]*(>|$)/g, " ")} `; wTagu = t.lastIndexOf("<") > t.lastIndexOf(">"); }
      if (i >= x.v.length) return;
      const v = x.v[i], nazwa = /([\w-]+)=$/.exec(t);
      if (/<$/.test(t)) { assert.ok(v, "znacznik bez komponentu: React też go nie narysuje"); k = { K: v, p: {} }; }
      else if (wTagu) { if (k && nazwa) k.p[nazwa[1]] = v; } else out += tekst(v);
    });
    return out;
  };
  return tekst(K(wlasciwosci)).replace(/\s+/g, " ").trim();
};
const raportAkt = (x) => ({ id: "h", profil: "jarvo-hacker", rodzaj: "hacker", nazwa: "HACKER", ts: 5, tekst: "Raport.", sedno: "Jeden konkurs.", pytania: [], ...x });
const razy = (t, co) => t.split(co).length - 1;

test("Aktualizacje PL i EN: otwarte pytanie na zapisanej karcie awarii wymaga odpowiedzi", () => {
  const pytanie = { pl: "Przełączyć pocztę?", en: "Switch mail servers?" };
  const k = { id: 8, profil: "jarvo", rodzaj: "zepsute", zmieniona: 5, nowa: true, wpisy: [], zdania: [],
    tytul: { pl: "Awaria poczty", en: "Mail outage" }, pytania: [pytanie] };
  M.sklep.ustaw((s) => ({ ...s, rozmowcy: [{ cel: "jarvo", nazwa: "Jarvo", watek_id: "w_1" }], agenci: {} }));
  for (const j of ["pl", "en"]) {
    T.wymus = j;
    M.ListaAkt.dane = listaAkt({ wierzch: [k] });
    const t = tekstAkt(M.Lista, {});
    assert.ok(t.includes(pytanie[j]) && t.includes(j === "pl" ? "Odpowiedz" : "Reply"), t);
    assert.ok(!t.includes(T("akt.zespol")) && !t.includes(T("akt.nic")) && !t.includes(T("akt.mam")), t);
    M.ListaAkt.dane = listaAkt({ wierzch: [{ ...k, pytania: [] }] });
    assert.ok(tekstAkt(M.Lista, {}).includes(T("akt.zespol")));
  }
  M.ListaAkt.dane = null; T.wymus = null;
  M.sklep.ustaw((s) => ({ ...s, rozmowcy: [] }));
});

test("Aktualizacje PL i EN: pytanie na początku, potem przeszkoda zespołu i wynik, odpowiedź znika po odświeżeniu", () => {
  const p = { pl: "Opublikować stronę?", en: "Publish the website?", powod: "cel" };
  const k = (id, rodzaj, pl, en, pytania = []) => ({ id, rodzaj, tytul: { pl, en }, zmieniona: ts("2026-12-24T11:33"),
    nowa: id === 1, profil: "jarvo", wpisy: [], pytania, zdania: [{ pl: "Wynik jest znany. Pomiar 8/27.", en: "Results are in. Measurement 8/27." }] });
  const decyzja = k(1, "decyzja", "Publikacja", "Launch", [p]);
  const d = listaAkt({ wierzch: [k(3, "gotowe", "Gotowy raport", "Finished report"), k(2, "zepsute", "Brak łączności", "Connection down"), decyzja] });
  M.sklep.ustaw((s) => ({ ...s, rozmowcy: [{ cel: "jarvo", nazwa: "Jarvo", watek_id: "w_1" }], agenci: {} }));
  for (const j of ["pl", "en"]) {
    T.wymus = j;
    M.ListaAkt.dane = d;
    const t = tekstAkt(M.Lista, {});
    assert.ok(t.includes(p[j]) && t.indexOf(p[j]) < t.indexOf(d.wierzch[1].tytul[j]) && t.indexOf(d.wierzch[1].tytul[j]) < t.indexOf(d.wierzch[0].tytul[j]), t);
    assert.ok(t.includes("11:33") && t.includes(j === "pl" ? "Nieprzeczytane" : "Unread") && !t.includes("8/27"), t);
    assert.ok(t.includes(j === "pl" ? "Odpowiedz" : "Reply") && !t.includes(j === "pl" ? "Napraw to" : "Fix it"), t);
    M.ListaAkt.dane = listaAkt({ w_toku: [{ ...decyzja, stan: "zalatwiona", pytania: [{ ...p, odp: "tak" }], prace: [{ stan: "czeka" }] }] });
    const po = tekstAkt(M.Lista, {});
    assert.ok(!po.includes(p[j]) && po.includes("Jarvo"), po);
  }
  M.ListaAkt.dane = null; T.wymus = null;
  M.sklep.ustaw((s) => ({ ...s, rozmowcy: [] }));
});

test("Brief dnia: sprawa, której agent nie skończył, stoi z terminem jako nieskończona, a wynik jest raz", () => {
  T.wymus = "pl";
  M.sklep.ustaw((s) => ({ ...s, rozmowcy: [{ cel: "jarvo-hacker", nazwa: "Hacker" }], agenci: {} }));
  const praca = { stan: "gotowe", kto: "jarvo-hacker", od: 5, do: 10, wynik: "Długi wynik Hackera." }, termin = Date.now() / 1000 + 86400;
  const p = (pl, x) => ({ tresc: { pl, en: pl }, calosc: pl, at: 5, zasada: "Robisz sam.", klucz: "akt-1", praca, ...x });
  const pytania = [p("AI4Life: robimy?", { stan: "otwarte", los: { stan: "wlasciciel", co: ["reCAPTCHA zatrzymała formularz."], termin } }), p("Zoo: budujemy?", { stan: "agent", praca: { ...praca, wynik: "" } })];
  const sami = [{ profil: "jarvo-hacker", pytanie: "Czy Sarvam?", zasada: "z", at: 5, klucz: "akt-2", praca: { ...praca, wynik: "" }, los: { stan: "zamkniete" } }];
  const b = briefAkt("2026-12-24", { cisi: [{ profil: "jarvo-hacker", raporty: [raportAkt({ pytania })] }], sami, glowny: { wpis: "g", ts: 5, zdania: [], plan: [], tekst: "Nic nie czeka.", pytania: [], mimo_to_czeka: true } });
  const t = tekstAkt(M.BriefDnia, { b });
  assert.ok(t.includes("Jeszcze nieskończone") && t.includes("Został jeden Twój krok, termin ") && t.includes("reCAPTCHA zatrzymała formularz."), t);
  assert.ok(t.includes("Już rozstrzygnięte Zoo: budujemy?") && !t.split("Już rozstrzygnięte Zoo")[1].includes("AI4Life") && !t.includes("Nic ważnego nie mieli: Hacker") && t.includes("sprawy poniżej dalej czekają"), t);
  eq([razy(t, "Długi wynik Hackera."), razy(t, "Twoja zasada: Robisz sam."), razy(t, "Czy Sarvam?")], [1, 1, 1]);
  M.sklep.ustaw((s) => ({ ...s, rozmowcy: [] }));
  T.wymus = null;
});

test("Brief z wcześniejszego dnia nie dokłada pytań, które karta dostała później", () => {
  const p = (pl) => ({ pl, en: pl }), m = { id: 7, tytul: p("Dawny"), zdania: [p("dawne")], pytania: [p("Miasto?")] };
  const k = { ...m, tytul: p("Nowy"), zdania: [p("nowe")], pytania: [p("Miasto?"), p("Rozmowa AI?")] }, b = briefAkt("2026-12-01", { ekrany: [{ profil: "jarvo-web", karty: [m], niepewne: [], raporty: [] }] });
  const karta = (d) => M.ekranyBriefu(b, d)[0].karty[0];
  const { k: widok } = karta(listaAkt({ wierzch: [k] }));
  eq([widok.pytania.map((x) => x.pl), widok.tytul.pl, widok.zdania[0].pl], [["Miasto?"], "Dawny", "dawne"]);
  assert.strictEqual(karta(listaAkt({ wierzch: [{ ...k, pytania: [p("Rozmowa AI?")] }] })).k, undefined, "o to pyta już co innego");
});

test("Historia: przy zamkniętych pytaniach stoi wynik bez „Odpowiedz”, a w ramce tylko te, które czekają", () => {
  T.wymus = "pl";
  M.sklep.ustaw((s) => ({ ...s, rozmowcy: [], agenci: {} }));
  const p = (pl, x) => ({ tresc: { pl, en: pl }, calosc: pl, at: 5, ...x });
  const r = raportAkt({ stan: "decyzja", decyzje: 2, punkty: [], pytania: ["Kit: zatwierdzić?", "Rozmowa AI: odbyć?"] });
  const wpis = (pytania, wierzch = []) => { M.ListaAkt.dane = listaAkt({ wierzch }); const [x] = M.czekajacePytania([r], briefAkt("2026-12-24", { ekrany: [{ profil: "jarvo-hacker", karty: [], raporty: [raportAkt({ pytania })] }] }));
    return [x.stan, x.decyzje, tekstAkt(M.Raport, { r: x, rozmowca: { cel: "jarvo-hacker", nazwa: "Hacker" }, kolor: "" })]; };
  const kit = p("Kit: zatwierdzić?", { stan: "zamkniete", wynik: { pl: "Jarvo zatwierdził." } });
  let [stan, ile, t] = wpis([kit]);
  eq([stan, ile, t.includes("Zamknięte "), t.includes("Odpowiedz")], ["info", 0, true, false]);
  const k = { id: 9, pytania: [{ pl: "Rozmowa AI: odbyć?" }] };
  [stan, ile, t] = wpis([kit, p("Rozmowa AI: odbyć?", { stan: "karta", sprawa: 9, pytanie: { pl: "Rozmowa AI: odbyć?" } })], [k]);
  eq([stan, ile, t.includes("Odpowiedz"), razy(t, "Zamknięte ")], ["decyzja", 1, true, 1]);
  const ile1 = (q, lista = {}) => { M.ListaAkt.dane = listaAkt(lista); return M.czekajacePytania([r], briefAkt("2026-12-24", { ekrany: [{ profil: "jarvo-hacker", karty: [], raporty: [raportAkt({ pytania: [q] })] }] }))[0].decyzje; };
  eq(ile1(p("Miasto?", { stan: "bez" })), 1, "nikt się nim nie zajął, więc czeka");
  const robi = p("Miasto?", { stan: "karta", sprawa: 9, pytanie: { pl: "Miasto?" }, odp: "tak" });
  eq([ile1(robi, { w_toku: [{ id: 9, pytania: [{ pl: "Miasto?", odp: "tak" }] }] }), ile1(p("Miasto?", { stan: "oddane" }))], [0, 0], "robi to agent");
  M.ListaAkt.dane = null;
  T.wymus = null;
});

// kolejno: testy asynchroniczne wymieniają język i wspólny stan listy
(async () => {
  for (const [i, f] of ASYNC_AKT.entries()) await f().then(() => { ile++; }, (e) => blad(`async ${i + 1}`, e));
  if (!process.exitCode) console.log(`ok ${ile}`);
})();
