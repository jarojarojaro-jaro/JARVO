"""Jarvo z gazetą (powitanie porannego briefu): poza „trzyma” z tego katalogu, gazeta i dłonie → gazeta.png i obraz w
hq/web/src/64-brief.js (`const JARVO_GAZETA`). Uruchomienie: python3 hq/web/postac/gazeta.py (Pillow)."""
import base64
import io
import re
from pathlib import Path

from PIL import Image

import warstwy

K = Path(__file__).parent
CEL = K.parent / "src/64-brief.js"
KONTUR, PAPIER, CIEN, LINIA = (0x0A, 0x0D, 0x14, 255), (0xFF, 0xFD, 0xF4, 255), (0xDD, 0xD8, 0xC6, 255), (0x9A, 0x96, 0x8A, 255)
CZERWONY, GRANAT, LIMONKA = (0xD4, 0x21, 0x3D, 255), (0x2A, 0x33, 0x4A, 255), (0xB8, 0xFF, 0x3D, 255)
LITERY = {"J": ("..#", "..#", "..#", "#.#", ".#."), "A": (".#.", "#.#", "###", "#.#", "#.#"), "R": ("##.", "#.#", "##.", "#.#", "#.#"),
          "V": ("#.#", "#.#", "#.#", ".#.", ".#."), "O": ("###", "#.#", "#.#", "#.#", "###")}


def wytnij(nazwa):
    return warstwy.domknij(warstwy.wytnij(Image.open(K / f"{nazwa}.png").convert("RGB")))


def gazeta(im, x0, y0, w, h):
    """Rozłożona gazeta: dwie strony, środek o piksel niżej niż brzegi."""
    r = im.load()
    srodek = x0 + w // 2
    dol = lambda x: 2 - round(abs(x - srodek) * 2 / (w // 2))
    for x in range(x0, x0 + w):
        d = dol(x)
        for y in range(y0 + d, y0 + h + d):
            brzeg = x in (x0, x0 + w - 1) or y in (y0 + d, y0 + h + d - 1)
            r[x, y] = KONTUR if brzeg else CIEN if x in (srodek - 1, srodek) or x == x0 + w - 2 or y == y0 + h + d - 2 else PAPIER
    p = lambda x, y, c: r.__setitem__((x, y + dol(x)), c)
    for n, z in enumerate("JARVO"):                                   # winieta na lewej stronie
        for j, rzad in enumerate(LITERY[z]):
            for i, c in enumerate(rzad):
                if c == "#":
                    r[x0 + 3 + n * 4 + i, y0 + 4 + j] = KONTUR
    for x in range(x0 + 3, srodek - 3):
        r[x, y0 + 11] = CZERWONY
    for j in range(13, h - 3, 2):                                     # szpalty tekstu
        for x in range(x0 + 3, srodek - 3):
            if x != x0 + 3 + (w // 2 - 6) // 2 and (x * 7 + j * 5) % 11:
                p(x, y0 + j, LINIA)
    for y in range(y0 + 3, y0 + 14):                                  # zdjęcie na prawej: miasto o świcie
        for x in range(srodek + 3, x0 + w - 4):
            wys = (5, 8, 4, 7, 9, 6)[(x - srodek) // 3 % 6]
            p(x, y, KONTUR if y0 + 14 - y <= wys else GRANAT)
    for x, y in ((4, 9), (8, 7), (14, 6), (17, 10)):
        if srodek + x < x0 + w - 4:
            p(srodek + x, y0 + y, LIMONKA)
    for j in range(16, h - 3, 2):
        for x in range(srodek + 3, x0 + w - 4):
            if (x * 5 + j * 3) % 9:
                p(x, y0 + j, LINIA)


def dlon(im, zrodlo, ramka, dx, dy, odbij=False):
    """Biała rękawica z pozy wzorcowej, z konturem, na gazecie."""
    c = zrodlo.crop(ramka)
    if odbij:
        c = c.transpose(Image.FLIP_LEFT_RIGHT)
    jasny = lambda q: q[3] and min(q[:3]) > 120 and max(q[:3]) - min(q[:3]) < 60
    m, r = c.load(), im.load()
    ma = {(i, j) for i in range(c.width) for j in range(c.height) if jasny(m[i, j])}
    for i, j in ma:
        for a, b in ((1, 0), (-1, 0), (0, 1), (0, -1)):
            if (i + a, j + b) not in ma:
                r[dx + i + a, dy + j + b] = KONTUR
    for i, j in ma:
        r[dx + i, dy + j] = m[i, j]


def narysuj():
    luz, trzyma = wytnij("luz"), wytnij("trzyma")
    im = trzyma.copy()
    r = im.load()
    zielony = lambda q: q[1] > 150 and q[1] > q[0] * 1.2 and q[2] < 130
    oczy = {(x, y): r[x, y] for y in range(30, 48) for x in range(52, 86) if zielony(r[x, y])}      # wzrok w gazetę
    for x, y in oczy:
        r[x, y] = r[66, 40]
    for (x, y), c in oczy.items():
        r[x, y + 3] = c
    # dłonie z wzoru wracają niżej, już na gazecie
    for x in range(im.width):
        for y in range(60, 96):
            if x >= 90 or (x < 60 and y >= 91 and min(r[x, y][:3]) > 120):
                r[x, y] = (0, 0, 0, 0) if x >= 90 else r[62, 100]
    gazeta(im, 44, 63, 52, 29)
    dlon(im, trzyma, (90, 62, 106, 76), 88, 74)
    dlon(im, luz, (48, 87, 59, 95), 42, 80)
    x0, y0, x1, y1 = im.getbbox()
    return im.crop((x0 - 1, y0, x1 + 1, y1))


if __name__ == "__main__":
    im = narysuj()
    im.save(K / "gazeta.png")
    buf = io.BytesIO()
    im.save(buf, "WEBP", lossless=True, quality=100, method=6)
    wiersz = f'const JARVO_GAZETA = {{ w: {im.width}, h: {im.height}, obraz: "data:image/webp;base64,{base64.b64encode(buf.getvalue()).decode()}" }};'
    if CEL.exists():
        tekst, ile = re.subn(r"^const JARVO_GAZETA = .*;$", lambda _: wiersz, CEL.read_text(), flags=re.M)
        if ile != 1:
            raise SystemExit("brak wiersza const JARVO_GAZETA")
        CEL.write_text(tekst)
    print(im.size, len(buf.getvalue()), "bajtów")
