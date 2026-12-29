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
console.log("ok");
