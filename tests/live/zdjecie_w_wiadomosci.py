"""na-czystej --ref main tests/live/zdjecie_w_wiadomosci.py

Wiadomość właściciela ze zdjęciem wygląda tak samo od Enter do zapisu: jedna karta obrazu, ten sam rozmiar, obraz
widoczny w każdej klatce (14.12 właściciel: „przez chwilę pokazuje inaczej, a później inaczej”; były 4 widoki w 260 ms).
Skrypt zapisuje stany dymka co klatkę przez 6 s na telefonie i na komputerze; kod wyjścia 1, gdy widok się zmienił.
"""
import json, os, struct, time, zlib
from pathlib import Path

def png(w, h):
    wiersz = b"\x00" + bytes([200, 60, 60]) * w
    dane = zlib.compress(wiersz * h, 9)
    def blok(t, d): return struct.pack(">I", len(d)) + t + d + struct.pack(">I", zlib.crc32(t + d) & 0xffffffff)
    return b"\x89PNG\r\n\x1a\n" + blok(b"IHDR", struct.pack(">IIBBBBB", w, h, 8, 2, 0, 0, 0)) + blok(b"IDAT", dane) + blok(b"IEND", b"")

PROBNIK = r"""
() => { window.__stany = []; const t0 = performance.now(); let ost = ''; const stare = new Set(document.querySelectorAll('.j-msg-ja'));
  const krok = () => {
    const m = [...document.querySelectorAll('.j-msg-ja')].filter(e => !stare.has(e)).pop();
    if (m) {
      const p = m.querySelector('.j-msg-pliki'), r = p ? p.getBoundingClientRect() : null;
      const dz = p ? [...p.children].map(e => { const b = e.getBoundingClientRect(), i = e.matches('img') ? e : e.querySelector('img');
        return { kl: e.className, w: Math.round(b.width), h: Math.round(b.height), img: !!i, zal: !!(i && i.complete && i.naturalWidth),
          iw: i ? Math.round(i.getBoundingClientRect().width) : 0, ih: i ? Math.round(i.getBoundingClientRect().height) : 0,
          t: (e.querySelector('.j-plik-t') || {}).innerText || '' }; }) : [];
      const s = JSON.stringify({ wpis: m.dataset.wpis ? 'zapisany' : 'wysylany', pw: r ? Math.round(r.width) : 0, ph: r ? Math.round(r.height) : 0, dz,
        babel: (m.querySelector('.j-babel') || {}).innerText || '' });
      if (s !== ost) { ost = s; window.__stany.push({ ms: Math.round(performance.now() - t0), ...JSON.parse(s) }); }
    }
    if (performance.now() - t0 < 6000) requestAnimationFrame(krok);
  }; requestAnimationFrame(krok); }
"""

def main():
    out = Path(os.environ["OBCHOD_OUT"]); wynik = {}
    from playwright.sync_api import sync_playwright
    with sync_playwright() as p:
        br = p.chromium.launch(executable_path=os.environ["OBCHOD_CHROME"], args=os.environ["OBCHOD_CHROME_ARGS"].split())
        for nazwa, (w, h, tel) in {"telefon": (390, 844, True), "komputer": (1366, 768, False)}.items():
            k = br.new_context(viewport={"width": w, "height": h}, has_touch=tel, is_mobile=tel)
            pg = k.new_page(); pg.goto(os.environ["PANEL"] + "#/o/f:jarvo", timeout=30000)
            pole = pg.locator("[data-kompozytor]").first; pole.wait_for(timeout=20000)
            pg.locator(".j-komp input[type=file]").first.set_input_files({"name": f"IMG_{int(time.time())}_{nazwa}.png", "mimeType": "image/png", "buffer": png(724, 1568)})
            pg.locator(".j-zal-x").first.wait_for(timeout=8000)
            pole.fill("Próba zdjęcia w panelu")
            pg.evaluate(PROBNIK); pole.press("Enter")
            pg.wait_for_timeout(1200); pg.screenshot(path=str(out / f"{nazwa}-1s.png"))
            pg.wait_for_timeout(5200); pg.screenshot(path=str(out / f"{nazwa}-6s.png"))
            wynik[nazwa] = pg.evaluate("window.__stany"); k.close()
        br.close()
    (out / "wynik.json").write_text(json.dumps(wynik, ensure_ascii=False, indent=1), encoding="utf-8")
    zle = 0
    for n, s in wynik.items():
        widoki = {json.dumps([{k: d[k] for k in ("kl", "w", "h", "img", "zal", "iw", "ih", "t")} for d in x["dz"]], ensure_ascii=False) for x in s}
        zapisany = any(x["wpis"] == "zapisany" for x in s)
        dobry = len(widoki) == 1 and zapisany and all(d["zal"] for x in s for d in x["dz"]) and all(x["dz"] for x in s)
        zle += not dobry
        print(n, "widoków zdjęcia:", len(widoki), "zapisana:", zapisany, "OK" if dobry else "BŁĄD")
        for x in s:
            print("  ", x["ms"], "ms", x["wpis"], [(d["kl"], d["w"], d["h"], d["zal"], d["t"].replace("\n", " / ")) for d in x["dz"]])
    raise SystemExit(1 if zle else 0)

main()
