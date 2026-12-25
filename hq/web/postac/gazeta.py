"""Jarvo z gazetą (powitanie porannego briefu): poza „trzyma” z tego katalogu, gazeta i dłonie → gazeta.png i obraz w
hq/web/src/64-brief.js (`const JARVO_GAZETA`). Uruchomienie: python3 hq/web/postac/gazeta.py (Pillow)."""
import base64
import io
import re
from pathlib import Path

from PIL import Image, ImageDraw

import warstwy

K = Path(__file__).parent
CEL = K.parent / "src/64-brief.js"
KONTUR, PAPIER, CIEN, LINIA = (0x0A, 0x0D, 0x14, 255), (0xFF, 0xFD, 0xF4, 255), (0xDD, 0xD8, 0xC6, 255), (0x9A, 0x96, 0x8A, 255)
CZERWONY, GRANAT, LIMONKA = (0xD4, 0x21, 0x3D, 255), (0x2A, 0x33, 0x4A, 255), (0xB8, 0xFF, 0x3D, 255)
REKAW_BARWA, REKAW_CIEN = (0xD8, 0x1F, 0x3E, 255), (0x9A, 0x14, 0x2C, 255)
REKAWICA, REKAWICA_CIEN = (0xF1, 0xEE, 0xE2, 255), (0xC4, 0xBF, 0xB0, 255)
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


REKAW = ((16, 57), (11, 61), (7, 66), (4, 73), (4, 80), (7, 86), (12, 88), (22, 88), (22, 57))   # lewy, od barku za kartkę
SZEW = ((10, 65), (7, 72), (7, 79), (9, 84))
PALEC = ("#####.", "#ooo##", "#oooo#", "#cco##")                                                     # od brzegu kartki w głąb


def rekawy(im, os2):
    """Rękawy kurtki po obu stronach osi (os2 = podwojony środek): lewy z REKAW, prawy jego odbiciem."""
    maska = Image.new("L", im.size)
    ImageDraw.Draw(maska).polygon([(x + 32, y) for x, y in REKAW], fill=255)
    szew = Image.new("L", im.size)
    ImageDraw.Draw(szew).line([(x + 32, y) for x, y in SZEW], fill=255)
    m, z, r = maska.load(), szew.load(), im.load()
    w = lambda x, y: 0 <= x < im.width and 0 <= y < im.height and m[x, y]
    for y in range(im.height):
        for x in range(im.width):
            if not m[x, y]:
                continue
            brzeg = not all(w(x + a, y + b) for a, b in ((1, 0), (-1, 0), (0, 1), (0, -1)))
            for lewy, xx in ((True, x), (False, os2 - x)):
                ciemny = z[x, y] or y > 82 or (not lewy and not w(x - 3, y))
                r[xx, y] = KONTUR if brzeg else REKAW_CIEN if ciemny else REKAW_BARWA


def palce(im, x, y, w):
    """Po trzy palce rękawicy na bocznych brzegach kartki, na tej samej wysokości; reszta dłoni jest za gazetą."""
    r = im.load()
    for n in range(3):
        for j, rzad in enumerate(PALEC + (PALEC[0],)):
            for i, c in enumerate(rzad):
                if c != ".":
                    for xx in (x + i, x + w - 1 - i):
                        r[xx, y + n * 4 + j] = {"#": KONTUR, "o": REKAWICA, "c": REKAWICA_CIEN}[c]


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
    # ręce z wzoru znikają: zostaje tułów, a rękawy i dłonie są rysowane od nowa, symetrycznie
    for y in range(58, 96):
        for x in range(im.width):
            if not 50 <= x <= 78:
                r[x, y] = (0, 0, 0, 0)
            elif x < 60 and y >= 91 and min(r[x, y][:3]) > 120:
                r[x, y] = r[62, 100]
    glowa = im.crop((0, 0, im.width, 58))
    rekawy(im, 128)
    im.alpha_composite(glowa)
    gazeta(im, 40, 63, 49, 29)
    palce(im, 40, 76, 49)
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
