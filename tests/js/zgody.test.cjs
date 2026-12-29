// Karta zgody na płatność (hq/web/src/15-os.js): kwota i odbiorca z opisu prośby. Uruchamia tests/test_zgody_panelu.py.
"use strict";
const fs = require("fs");
const path = require("path");
const vm = require("vm");
const assert = require("assert");
const src = (f) => fs.readFileSync(path.join(__dirname, "..", "..", "hq", "web", "src", f), "utf8");
const M = vm.runInNewContext(`let HQ_LANG = null; const React = {};\n${src("04-i18n.js")}\n${src("14-czas.js")}\n${src("15-os.js")}\n;({ Os, SLOWNIK })`,
  { Intl, console, URLSearchParams, setTimeout, clearTimeout });
const { Os, SLOWNIK } = M;
const opis = (t) => Os.opisPlatnosci({ opis: `jarvo-zgody (tryb auto): ${t}` });
const KONIEC = ". Zgoda = Twoje „tak” dla tej jednej płatności.";
const jest = (t, d) => assert.deepStrictEqual(JSON.parse(JSON.stringify(opis(t))), { ilosc: "", za: "", narzedzie: "", ...d }, t);

jest(`zapłata: 1 234,50 zł, odbiorca: Młyn, Kaszuby (narzędzie kasa, zaplac)${KONIEC}`,
  { kwota: "1 234,50 zł", odbiorca: "Młyn, Kaszuby", narzedzie: "kasa, zaplac" });
jest(`zapłata: 25 PLN (2 × 15 PLN = 30 PLN), ilość: 3, odbiorca: Młyn (też: ***), za: mąka (typ 500) (narzędzie zaplac)${KONIEC}`,
  { kwota: "25 PLN (2 × 15 PLN = 30 PLN)", ilosc: "3", odbiorca: "Młyn (też: ***)", za: "mąka (typ 500)", narzedzie: "zaplac" });
// wtyczka ucina długi opis: kwota i odbiorca zostają
jest("zapłata: 5 zł, odbiorca: Sklep\nz długą nazwą, za: Bardzo długi tyt", { kwota: "5 zł", odbiorca: "Sklep\nz długą nazwą", za: "Bardzo długi tyt" });
for (const inny of ["zapis pliku (zapłata: 5 zł, odbiorca: X)", "płatność albo zakup (skrypt): `kup`"]) assert.strictEqual(opis(inny), null, inny);
assert.strictEqual(Os.ryzyko({ opis: "jarvo-zgody (tryb auto): płatność albo zakup (delete): `rm x`" }), "platnosc");
assert.strictEqual(Os.ryzyko({ opis: "jarvo-zgody (tryb auto): usunięcie konta (skrypt przeglądarki): `kod`" }), "konto");
assert.strictEqual(Os.rodzajZgody({ opis: "rm: jarvo-zgody (tryb auto): zapłata: 5 zł" }), null);
for (const k of ["zgoda.r_konto", "zgoda.r_platnosc", "zgoda.p_odbiorca", "zgoda.p_ilosc", "zgoda.p_za", "zgoda.p_narzedzie", "zgoda.p_brak"]) {
  assert.ok(SLOWNIK.pl[k] && SLOWNIK.en[k] && SLOWNIK.pl[k] !== SLOWNIK.en[k], k);
}
// prośby naraz: jedna odpowiedź nie rusza pozostałych, a linia po niej mówi, czego dotyczyła
const zwykle = (x) => JSON.parse(JSON.stringify(x));
const p1 = { request_id: "1", opis: `jarvo-zgody (tryb auto): zapłata: 120 zł, odbiorca: Młyn (narzędzie zaplac)${KONIEC}` };
const p2 = { request_id: "2", opis: "x", polecenie: "rm -rf b" }, p3 = { request_id: "3", polecenie: "rm c" };
const trzy = { ...p1, nastepne: [p2, p3] };
const numery = (z) => zwykle(Os.prosby(z).map((x) => x.request_id));
assert.deepStrictEqual(numery(trzy), ["1", "2", "3"]);
assert.deepStrictEqual(numery(Os.bezProsby(trzy, "1")), ["2", "3"]);
assert.deepStrictEqual(numery(Os.bezProsby(trzy, "2")), ["1", "3"]);
assert.strictEqual(Os.bezProsby(p1, "1"), null);
assert.deepStrictEqual(numery({ ...p1, wygasla: true }), []);
let odp = Os.dodajOdpowiedz(null, p2, p1, "deny");
odp = Os.dodajOdpowiedz(odp, null, p2, "once");
assert.deepStrictEqual(zwykle(odp.map((o) => [o.request_id, o.wybor, o.czego])), [["1", "deny", "120 zł, Młyn"], ["2", "once", "rm -rf b"]]);
assert.deepStrictEqual(zwykle(Os.dodajOdpowiedz(odp, null, p3, "once")), [{ wybor: "once", request_id: "3", inne: false, czego: "" }]);
console.log("ok");
