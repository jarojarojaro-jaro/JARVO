"""Robot (z oryginalnej grafiki, sprowadzony do prawdziwej siatki pikseli) i latarnia.
Wynik: Px-y składane do atlasu w swiat.py."""
import math
import os
from PIL import Image
from px import Px, P, BAYER

ROBOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "robot-front.png")
RW, RH = 56, 91
HEAD = 43          # wiersze głowy (z anteną); reszta to ciało
PAL = [P[k] for k in ("m0", "m1", "m2", "m4", "m5", "w0", "w1", "w2", "w3", "c1", "c2", "c3", "c4", "c5", "l3", "l2")]


def _near(c):
    return min(PAL, key=lambda q: 2 * (q[0] - c[0]) ** 2 + 4 * (q[1] - c[1]) ** 2 + 3 * (q[2] - c[2]) ** 2)


def robot():
    src = Image.open(ROBOT).convert("RGBA").resize((RW, RH), Image.BOX).load()
    r = Px(RW, RH)
    for y in range(RH):
        for x in range(RW):
            c = src[x, y]
            if c[3] >= 120:
                r.dot(x, y, _near(c))
    # antena: czysty kwadrat w kolorze Circuit
    for y in range(9):
        for x in range(42, 52):
            if y < 9:
                r.p[x, y] = (0, 0, 0, 0)
    r.rect(43, 0, 7, 7, "m0")
    r.rect(44, 1, 5, 5, "l3")
    r.rect(44, 1, 5, 1, "l4")
    r.rect(45, 7, 3, 3, "m0")
    r.rect(46, 6, 1, 4, "l2")
    # ekran: równe, ciemne tło pod oczy z canvasa
    for y in range(15, 38):
        for x in range(11, 44):
            if r.get(x, y)[3] and sum(r.get(x, y)[:3]) < 200:
                r.dot(x, y, "m0" if y > 17 or x > 20 - y // 3 else "m1")
    return r


def split(r):
    head, body = Px(RW, RH), Px(RW, RH)
    for y in range(RH):
        for x in range(RW):
            (head if y < HEAD else body).p[x, y] = r.p[x, y]
    bare = Px(RW, RH)
    for y in range(HEAD, RH):
        for x in range(RW):
            if y >= 68 or 15 <= x <= 41:
                bare.p[x, y] = body.p[x, y]
    # boki kurtki po zdjęciu rąk
    for y in range(HEAD + 3, 68):
        for x, inn in ((15, 16), (41, 40)):
            bare.dot(x, y, "m0")
            if bare.get(inn, y)[3] == 0 or sum(bare.get(inn, y)[:3]) > 600 or sum(bare.get(inn, y)[:3]) < 120:
                bare.dot(inn, y, "c3")
    # resztki dłoni schowane pod kurtką
    for y in range(58, 68):
        for x in list(range(16, 19)) + list(range(38, 41)):
            c = bare.get(x, y)
            if c[3] and c[0] > 180 and c[1] > 150:
                bare.dot(x, y, "c4" if y < 65 else "m2")
    return head, body, bare


def arm(pts, up=True):
    """Ręka jako łamana: rękaw kurtki, ściągacz i biała rękawica. Płótno 40x64, bark w pts[0]."""
    a = Px(44, 72)

    def cap(p, q, r0, c):
        n = max(abs(q[0] - p[0]), abs(q[1] - p[1])) * 2 + 1
        for k in range(int(n) + 1):
            t = k / n
            x, y = p[0] + (q[0] - p[0]) * t, p[1] + (q[1] - p[1]) * t
            a.disc(x, y, r0, c)
    s, e, h = pts
    cap(s, e, 4.4, "c4")
    cap(e, h, 3.9, "c4")
    # cień po prawej/dole i światło po lewej/górze
    base = a.im.copy().load()
    for y in range(a.h):
        for x in range(a.w):
            if base[x, y][3]:
                if x + 2 >= a.w or not base[min(a.w - 1, x + 2), min(a.h - 1, y + 1)][3]:
                    a.dot(x, y, "c3")
                elif x < 2 or not base[max(0, x - 2), max(0, y - 1)][3]:
                    a.dot(x, y, "c5")
    # ściągacz i dłoń
    d = math.hypot(h[0] - e[0], h[1] - e[1])
    ux, uy = (h[0] - e[0]) / d, (h[1] - e[1]) / d
    a.disc(h[0], h[1], 4, "c3")
    g = (h[0] + ux * 5, h[1] + uy * 5)
    a.disc(g[0], g[1], 4.6, "w2")
    a.disc(g[0] - .8, g[1] - .8, 3.7, "w0")
    # kciuk
    a.disc(g[0] + uy * 4.2, g[1] - ux * 4.2, 1.8, "w1")
    a.outline("m0")
    return a, (round(g[0]), round(g[1]))


LW, LH = 64, 152
CX = 32


def latarnia():
    """Latarnia: kolor, mapa materiałów (z niej robi się rysunek techniczny) i miejsce na lampę."""
    t, mat = Px(LW, LH), {}

    def put(x, y, c, m):
        if 0 <= x < LW and 0 <= y < LH:
            t.dot(x, y, c)
            mat[x, y] = m

    def shade(dx, hw, x, y, ramp):
        """Walec: ramp od światła do cienia, z ditherem na granicach."""
        u = (dx / hw + 1) / 2                      # 0 lewa, 1 prawa
        v = abs(u - .3) / .7 * (len(ramp) - .6)
        k = int(v)
        if (v - k) * 16 > BAYER[y & 3][x & 3] + .5:
            k += 1
        return ramp[min(len(ramp) - 1, k)]
    RED, WHT = ["c5", "c4", "c4", "c3", "c2"], ["w0", "w1", "w1", "w2", "w4"]
    STO = ["m6", "m5", "m5", "m4", "m3"]
    # iglica
    for y in range(0, 10):
        put(CX, y, "m6", "rod"); put(CX - 1, y, "m4", "rod") if y > 3 else None
    for y in range(2, 5):
        for x in range(CX - 2, CX + 2):
            put(x, y, "c5" if x < CX else "c3", "ball")
    # kopuła
    for y in range(9, 24):
        k = (y - 9) / 14
        hw = 2 + 15 * (k ** .62)
        for dx in range(-round(hw), round(hw)):
            put(CX + dx, y, shade(dx, hw, CX + dx, y, RED), "dome")
    for x in range(CX - 18, CX + 18):
        put(x, 24, "c3", "eave"); put(x, 25, "c2", "eave")
    # laterna: szyby między słupkami, w środku puste gniazdo lampy
    for y in range(26, 42):
        for x in range(CX - 14, CX + 14):
            d = x - (CX - 14)
            if d in (0, 1, 26, 27) or d in (8, 19):
                put(x, y, "w1" if d < 14 else "w3", "post%d" % (d // 7))
            else:
                g = "m3" if (x + y) % 11 < 2 else "m2"
                put(x, y, g, "glass")
    for x in range(CX - 14, CX + 14):
        put(x, 41, "m4", "sill")
    # galeria z barierką
    for x in range(CX - 21, CX + 21):
        put(x, 42, "m6", "deck"); put(x, 43, "m5", "deck"); put(x, 44, "m3", "deck")
    for x in list(range(CX - 21, CX - 14)) + list(range(CX + 14, CX + 21)):
        put(x, 34, "w2", "rail")
        if (x - CX) % 3 == 0:
            for y in range(35, 42):
                put(x, y, "w3", "rail")
    for y in range(45, 52):
        hw = 18 - (y - 45) * .8
        for dx in range(-round(hw), round(hw)):
            put(CX + dx, y, shade(dx, hw, CX + dx, y, STO), "neck")
    # trzon: spiralny pas crimson i Warm White
    Y0, Y1 = 52, 138
    for y in range(Y0, Y1):
        k = (y - Y0) / (Y1 - Y0)
        hw = 12.5 + 7.5 * k + 2.2 * k ** 4
        for dx in range(-round(hw), round(hw)):
            ang = math.asin(max(-1, min(1, (dx + .5) / hw)))
            s = (y - Y0 + ang / math.pi * 30) % 44
            red = s < 22
            put(CX + dx, y, shade(dx, hw, CX + dx, y, RED if red else WHT), "red" if red else "white")
    # okna
    for wx, wy in ((CX - 3, 62), (CX + 3, 86), (CX - 5, 107)):
        for y in range(wy, wy + 9):
            for x in range(wx - 3, wx + 3):
                edge = x in (wx - 3, wx + 2) or y in (wy, wy + 8)
                if y == wy and x in (wx - 3, wx + 2):
                    continue
                put(x, y, "m4" if edge else "m1", "winf" if edge else "win")
    # cokół z kamienia i drzwi
    for y in range(Y1, LH):
        hw = 25 if y < Y1 + 3 else 27 if y < LH - 3 else 30
        for dx in range(-hw, hw):
            c = shade(dx, hw, CX + dx, y, STO)
            row = (y - Y1) // 4
            if (y - Y1) % 4 == 3 or (dx + row * 5) % 11 == 0:
                c = "m3"
            put(CX + dx, y, c, "cap" if y < Y1 + 3 else "plinth" if y < LH - 3 else "step")
    for y in range(120, LH - 3):
        for x in range(CX - 6, CX + 6):
            if y < 124 and abs(x + .5 - CX) > (y - 119) * 1.5:
                continue
            edge = x in (CX - 6, CX + 5) or y < 122 or (y < 124 and abs(x + .5 - CX) > (y - 120) * 1.5)
            put(x, y, "m4" if edge else "c2" if x % 3 else "c1", "doorf" if edge else "door")
    put(CX + 2, 136, "l3", "knob"); put(CX + 2, 137, "l3", "knob")
    return t, mat


def rysunek(mat):
    """Rysunek techniczny: krawędzie materiałów latarni (piksele latarni) i dopiski kreślarskie (poza nią)."""
    ink = Px(LW, LH)
    for (x, y), m in mat.items():
        n = [mat.get((x + 1, y)), mat.get((x, y + 1)), mat.get((x - 1, y)), mat.get((x, y - 1))]
        if None in n or n[0] != m or n[1] != m:
            ink.dot(x, y, "m2")
    ex = Px(100, LH + 12)                       # przesunięcie: +18 w x, +4 w y
    ox, oy = 18, 4
    for y in range(-3, LH + 5):                 # oś
        if y % 9 not in (5, 7):
            ex.dot(CX + ox, y + oy, "c4")
    x = CX + ox + 41                            # wymiar wysokości
    for y in range(9, LH):
        ex.dot(x, y + oy, "m5")
    for y0, s in ((9, 1), (LH - 1, -1)):
        for k in range(1, 4):
            ex.dot(x - k, y0 + oy + s * k, "m5"); ex.dot(x + k, y0 + oy + s * k, "m5")
        for q in range(x - 12, x + 5, 2):
            ex.dot(q, y0 + oy, "m5")
    for y in (52, 95, 138):                     # podziałki
        for q in range(x - 3, x + 1):
            ex.dot(q, y + oy, "m5")
    for q in range(CX + ox - 38, x + 6):        # ziemia
        ex.dot(q, LH + oy, "m2")
        if q % 4 == 0:
            ex.dot(q - 1, LH + oy + 1, "m5"); ex.dot(q - 2, LH + oy + 2, "m5"); ex.dot(q - 3, LH + oy + 3, "m5")
    for a in range(0, 360, 6):                  # kółko wokół lampy
        if a // 12 % 2:
            ex.dot(round(CX - .5 + ox + 22 * math.cos(math.radians(a))), round(33.5 + oy + 22 * math.sin(math.radians(a))), "c4")
    for k in range(0, 20):                      # promienie z lampy
        if k % 4 < 2:
            ex.dot(CX + ox - 24 - k // 2 - 0, round(33 + oy - 4 - k * .35), "c4")
            ex.dot(CX + ox - 24 - k // 2 - 0, round(33 + oy + 4 + k * .35), "c4")
    return ink, ex
