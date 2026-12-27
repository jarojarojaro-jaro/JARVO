const assert = require("node:assert/strict");

// Lista „4 subagentów pracuje” nad polem wiadomości: rozwinięty pomocnik z odpowiedzią dłuższą niż lista. 27.12 jego nagłówek
// znikał za górną krawędzią listy, a 24.12 sama lista wypychała belkę i „Wyślij” poza ekran.
module.exports = async function ukladPrac(page, base, id, zrzut) {
  const od = Date.now() / 1000 - 600;
  const podagenci = [1, 2, 3, 4].map((n) => ({ id: `w.${n}.1`, nazwa: `Neon sprawdza raport, kawałek R0${n}`, model: "gemini-4-neon-high", poziom: "high",
    rodzaj: "agent", stan: "pracuje", faza: "", narzedzie: "agy", od, koniec: null, podglad: true, opis: "Weryfikacja raportu w kodzie." }));
  const rozmowca = { klucz: "s:uklad", nazwa: "Układ", nazwa_en: "Układ", opis: "", opis_en: "", zaplecze: "omp", cel: "uklad", stan: "wolny",
    kolejnosc: 99, watek_id: id, podagenci, podagenci_at: od + 9e9 };
  const tekst = Array.from({ length: 80 }, (_, i) => `Akapit ${i + 1}: treść odpowiedzi pomocnika, która jest dłuższa niż lista.`).join("\n\n");
  await page.route((u) => u.pathname.endsWith("/jarvo-hq/app"), async (r) => {
    const odp = await r.fetch(), dane = await odp.json();
    await r.fulfill({ response: odp, json: { ...dane, rozmowcy: [...dane.rozmowcy, rozmowca] } });
  });
  await page.route((u) => u.pathname.includes(`/rozmowy/${id}/praca/`), (r) => r.fulfill({ json: { rodzaj: "log", tekst: "27.12 02:50 neon R09 start",
    od: 0, zlecenie: "Sprawdź raport", polecenie: "", odpowiedz: { nazwa: "", tekst } } }));
  await page.goto(`${base}/jarvo#/o/s:uklad`);
  const belka = page.locator(".j-po-g"), wiersze = page.locator(".j-po-w"), lista = page.locator(".j-po-l");
  await belka.click();
  assert.equal(await wiersze.count(), 4);
  const pole = async (l) => { const b = await l.boundingBox(); return { gora: b.y, dol: b.y + b.height, x: b.x + b.width / 2 }; };
  const wys = page.viewportSize().height;
  const wEkranie = async (gdzie) => {
    const b = await pole(belka), w = await pole(page.locator(".j-wyslij")), l = await pole(lista), k = await pole(page.locator(".j-komp"));
    assert.ok(b.gora >= 40 && w.dol <= wys, `${gdzie}: belka ${b.gora}, „Wyślij” do ${w.dol} z ${wys}`);
    assert.ok(l.gora >= 40 && Math.abs(l.dol - b.gora) < 2 && b.dol <= k.gora, `${gdzie}: lista ${l.gora}-${l.dol} nad belką ${b.gora}-${b.dol}, a ta nad polem ${k.gora}`);
  };
  for (const n of [0, 2, 3]) {
    const gdzie = `${page.viewportSize().width}x${wys}, wiersz ${n + 1}`, wiersz = wiersze.nth(n);
    await wiersz.scrollIntoViewIfNeeded();
    await wiersz.click();
    await page.locator(".j-po-p .j-msg-t").first().waitFor({ state: "attached" });
    await page.waitForTimeout(200);
    await wEkranie(gdzie);
    const uGory = async (kiedy) => {
      const l = await pole(lista), w = await pole(wiersz);
      assert.ok(w.gora >= l.gora - 1 && w.gora <= l.gora + 8, `${gdzie}, ${kiedy}: nagłówek od ${w.gora}, lista od ${l.gora}`);
      return w;
    };
    await uGory("po rozwinięciu");
    if (zrzut && n === 2) await page.screenshot({ path: zrzut });
    await page.locator(".j-po-p").evaluate((el) => { el.scrollTop = 300; });
    await lista.evaluate((el) => { el.scrollTop += 40; });
    await uGory("po przewinięciu treści");
    // stuknięcie tam, gdzie widać nagłówek, trafia w niego, a nie w treść ani w belkę: zwija, rozwija i znowu zwija
    for (const stan of ["false", "true", "false"]) {
      const w = await pole(wiersz), l = await pole(lista);
      assert.ok(w.gora >= l.gora - 1 && (w.gora + w.dol) / 2 < l.dol, `${gdzie}, przed ${stan}: nagłówek ${w.gora}-${w.dol}, lista ${l.gora}-${l.dol}`);
      await page.mouse.click(w.x, (w.gora + w.dol) / 2);
      assert.equal(await wiersz.getAttribute("aria-expanded"), stan, `${gdzie}: stuknięcie w nagłówek, aria-expanded`);
      await page.waitForTimeout(300);
      await wEkranie(`${gdzie}, rozwinięty ${stan}`);
    }
  }
};
