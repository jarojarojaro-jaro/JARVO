const assert = require("node:assert/strict");

// Oddana część tury i dalsze kroki są osobnymi pozycjami osi. Drugi agent ma też „Odpowiedz”.
module.exports = async function ukladKrokow(page, base, id, koordynator, drugi) {
  const pozycje = [koordynator, drugi].flatMap((agent, i) => {
    const ts = 100 + i * 10;
    return [
      { id: `a${i}`, rodzaj: "agent", agent, ts, tekst: i ? "OK" : "Pierwsza część jest gotowa. Sprawdzam pozostałe wyniki.", oddane: true },
      { id: `k${i}`, rodzaj: "kroki", agent, ts: ts + 1, kroki: [{ ts: ts + 1, narzedzie: "bash" }, { ts: ts + 2, narzedzie: "read" }] },
    ];
  });
  await page.route((u) => u.pathname.endsWith(`/rozmowy/${id}/os`), (r) => r.fulfill({ json: { pozycje } }));
  await page.goto(`${base}/jarvo#/r/${id}`);
  for (const i of [0, 1]) {
    const akcje = page.locator(`[data-pozycja="a${i}"] .j-msg-akcje button`);
    const kroki = page.locator(".j-msg-kroki .j-kroki-b").nth(i);
    await kroki.waitFor();
    assert.equal(await akcje.count(), i + 1);
    for (const otwarte of [false, true]) {
      if (otwarte) await kroki.click();
      await akcje.first().hover();
      assert.equal(await kroki.getAttribute("aria-expanded"), String(otwarte));
      const dol = await akcje.evaluateAll((przyciski) => Math.max(...przyciski.map((b) => b.getBoundingClientRect().bottom)));
      const odstep = (await kroki.boundingBox()).y - dol;
      assert.ok(odstep > 0, `Akcje i kroki: odstęp ${odstep} px`);
    }
  }
};
