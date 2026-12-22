"""Świat strony: piętra wieży Jarva (tła), stropy (warstwa przed windą), atlas postaci, napisy pięter.
Wszystko w siatce 1 piksel = 1 piksel, przeglądarka powiększa całkowitą liczbę razy.

    python3 tools/swiat.py            # zapisuje assets/*.webp i assets/atlas.json (dane do app.js)
"""
import json
import math
import os
import random
from PIL import Image
from px import Px, P, BAYER
import postacie as po

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "assets")
W, C = 600, 400           # szerokość tła i oś szybu windy
S = 80                    # połowa szerokości szybu
R = random.Random(7)


def shaft(a, y0, h, back, rail, hi, lo):
    """Szyb windy: wnęka z cieniem po lewej i dwie prowadnice."""
    a.rect(C - S, y0, 2 * S, h, back)
    a.dith(C - S, y0, 26, h, lo, lambda x, y: .75 - (x - (C - S)) / 30)
    for x in (C - S, C + S - 5):
        a.rect(x, y0, 5, h, rail)
        a.rect(x, y0, 1, h, hi)
        a.rect(x + 4, y0, 1, h, lo)
        for y in range(y0 + 6, y0 + h, 16):
            a.rect(x + 2, y, 1, 3, lo)


def cloud(a, x, y, w, c, hi=None):
    n = max(3, w // 12)
    for k in range(n):
        q = x + round(k * w / n)
        r = 3 + round(5 * math.sin((k + .6) / n * math.pi)) + R.randint(0, 2)
        for j in range(r):
            ww = round((1 - (j / r) ** 2) ** .5 * r * 1.7)
            a.rect(q - ww, y - j, ww * 2, 1, c)
        if hi:
            a.rect(q - r, y - r + 1, r, 1, hi)
    a.rect(x - 14, y, w + 22, 2, c)
    a.dith(x - 26, y + 1, w + 48, 1, c, .6)


# ---------------------------------------------------------------- dach: zachód słońca nad miastem
def hero():
    H = 430
    a = Px(W, H, "m1")
    base = H - 44
    a.vgrad(0, base - 230, W, 232, ["m1", "m1", "17111F", "c0", "c1", "c2", "c3", "c4"])
    a.rect(0, base, W, 44, "m1")
    # słońce
    sx, sy, r = C, base - 52, 78
    for y in range(sy - r, base):
        for x in range(sx - r, sx + r + 1):
            if (x - sx) ** 2 + (y - sy) ** 2 <= r * r:
                t = (y - (sy - r)) / (2 * r) * 3.4
                k = int(t)
                ramp = ["c5", "c6", "c7", "FFD9AE", "FFD9AE"]
                a.dot(x, y, ramp[min(4, k + ((t - k) * 16 > BAYER[y & 3][x & 3] + .5))])
    a.dith(sx - r - 12, sy - r - 12, 2 * r + 24, base - sy + r + 12, "c4",
           lambda x, y: .42 if r < math.hypot(x - sx, y - sy) < r + 5 else .16 if r < math.hypot(x - sx, y - sy) < r + 11 else 0)
    # chmury
    cloud(a, 150, base - 104, 84, "c2", "c3")
    cloud(a, 30, base - 76, 120, "c2", "c4")
    cloud(a, 250, base - 56, 56, "c3", "c5")
    cloud(a, 470, base - 92, 90, "c2", "c4")
    cloud(a, 424, base - 40, 60, "c4", "c6")
    # miasto: dalekie i bliskie
    def city(hmin, hmax, c, win, dens, seed, gap=(10, 26)):
        q = random.Random(seed)
        x = -4
        while x < W:
            w, h = q.randint(*gap), q.randint(hmin, hmax)
            if abs(x + w / 2 - C) < 74:
                h = round(h * .42)
            a.rect(x, base - h, w, h, c)
            k = q.random()
            if k < .25:
                a.rect(x + w // 2, base - h - 7, 1, 7, c)
            elif k < .45:
                a.rect(x + 3, base - h - 3, max(2, w - 6), 3, c)
            elif k < .6:
                for j in range(w // 2):
                    a.rect(x + j, base - h - j // 2 - 1, w - 2 * j, 1, c)
            for yy in range(base - h + 4, base - 2, 5):
                for xx in range(x + 2, x + w - 2, 4):
                    if q.random() < dens:
                        a.rect(xx, yy, 2, 2, q.choice(win))
            x += w
    city(26, 62, "c2", ["c3", "c4"], .16, 3)
    city(12, 42, "19101C", ["c6", "FFD9AE", "c3", "c3"], .2, 11, (14, 30))
    # sprzęt na dachu: zbiornik, komin, talerz anteny, rury
    def tank(x):
        for q in (x, x + 22):
            a.rect(x + 1 if q == x else q, base - 18, 2, 18, "m0")
        a.line(x + 2, base - 1, x + 22, base - 17, "m0"); a.line(x + 22, base - 1, x + 2, base - 17, "m0")
        a.box(x - 3, base - 46, 30, 29, "m3", "m0")
        for k in range(1, 28, 4):
            a.rect(x - 3 + k, base - 45, 1, 27, "m2")
        a.rect(x + 21, base - 45, 4, 27, "m2"); a.rect(x - 2, base - 45, 2, 27, "c3")
        a.rect(x - 3, base - 36, 30, 1, "m0"); a.rect(x - 3, base - 25, 30, 1, "m0")
        for j in range(9):
            a.rect(x - 5 + j * 2, base - 47 - j, 34 - j * 4, 1, "m0")
            a.rect(x - 4 + j * 2, base - 47 - j, 5, 1, "c3")
    tank(120)
    a.box(214, base - 22, 16, 22, "m2", "m0"); a.rect(211, base - 26, 22, 5, "m0"); a.rect(212, base - 25, 20, 2, "m3")
    a.box(236, base - 14, 11, 14, "m2", "m0")
    for j in range(13):                            # talerz
        w = round((169 - (j - 0) ** 2) ** .5)
        a.rect(286 - w, base - 26 + j, w * 2, 1, "m0")
        a.rect(286 - w + 1, base - 26 + j, max(0, w * 2 - 2), 1, "m4" if j < 3 else "m3")
    a.rect(285, base - 34, 1, 9, "m0"); a.rect(284, base - 36, 3, 3, "c4"); a.rect(284, base - 14, 4, 14, "m0")
    a.box(508, base - 30, 34, 30, "m2", "m0")      # wentylator
    a.disc(525, base - 15, 11, "m0"); a.disc(525, base - 15, 9, "m1")
    for k in range(4):
        t = k * math.pi / 2 + .5
        a.line(525, base - 15, round(525 + 8 * math.cos(t)), round(base - 15 + 8 * math.sin(t)), "m5", 2)
    a.rect(560, base - 50, 2, 50, "m0"); a.rect(552, base - 46, 18, 1, "m0"); a.rect(554, base - 38, 14, 1, "m0")
    a.rect(560, base - 53, 2, 3, "c5")
    return a


def dach():
    """Attyka przed windą: 44 piksele, od krawędzi dachu do pierwszego piętra."""
    a = Px(W, 44, "m2")
    a.rect(0, 0, W, 5, "m4"); a.rect(0, 0, W, 1, "c6"); a.rect(0, 1, W, 1, "m6"); a.rect(0, 5, W, 2, "m0")
    for j, y in enumerate(range(7, 34, 6)):
        for x in range(-(j % 2) * 9, W, 18):
            q = R.random()
            a.rect(x, y, 17, 5, "m3" if q < .75 else "343D50" if q < .87 else "1D2432")
            a.rect(x, y, 17, 1, "2C3547")
    a.rect(0, 37, W, 7, "m4"); a.rect(0, 37, W, 1, "m6"); a.rect(0, 42, W, 2, "m1")
    for x in range(8, W, 24):
        a.rect(x, 40, 2, 1, "m1")
    return a


# Piętra mają do 300 pikseli z podłogą (16). Okno pokazuje je w całości: na niskim oknie strona obcina górę tła,
# więc wszystko, co ważne, stoi do 200 pikseli nad podłogą. Pod napisem po lewej (x do ok. 265) rzeczy mają do 66,
# wyższe stoją przy szybie (x 270-315) i po prawej.
PH = 300


# ---------------------------------------------------------------- poddasze: terminal
def term():
    a = Px(W, PH, "m2")
    f = PH - 16
    for x in range(0, W, 40):
        a.rect(x, 0, 1, f, "m1"); a.rect(x + 1, 0, 1, f, "1C2331")
    for y in (f - 100, f - 180, f - 260):
        a.rect(0, y, W, 1, "m1"); a.rect(0, y + 1, W, 1, "1C2331")
    shaft(a, 0, f, "m1", "m4", "m6", "m0")
    # kable z terminala do szafy
    for k, c in enumerate(("c4", "c3", "l2")):
        for x in range(150 + k * 14, C - S):
            yy = f - 74 + k * 5 + round(8 * math.sin(x / 38 + k) * (1 if x < 300 else .4))
            a.rect(x, yy, 1, 2, c); a.dot(x, yy + 2, "m1")
    # szafy serwerowe po prawej
    for x, n in ((490, 11), (532, 9), (574, 11)):
        h = 10 + n * 12
        a.box(x, f - h, 38, h, "m3", "m0", "m5", "m1")
        for j in range(n):
            y = f - h + 6 + j * 12
            a.rect(x + 4, y, 30, 9, "m1"); a.rect(x + 4, y, 30, 1, "m4")
            for q in range(5):
                a.rect(x + 7 + q * 3, y + 4, 2, 2, R.choice(["l3", "l3", "m4", "l1", "c4"]))
            a.rect(x + 25, y + 3, 6, 1, "m4"); a.rect(x + 25, y + 5, 6, 1, "m4")
    # blat z narzędziami pod terminalem
    t = f - 34
    a.rect(40, t, 266, 5, "m5"); a.rect(40, t, 266, 1, "m7"); a.rect(40, t + 4, 266, 1, "m1")
    for x in (52, 160, 288):
        a.rect(x, t + 5, 6, 29, "m4"); a.rect(x + 5, t + 5, 1, 29, "m1")
    a.box(70, t + 8, 82, 24, "m3", "m0", "m4"); a.rect(104, t + 18, 14, 2, "m6"); a.rect(70, t + 13, 82, 1, "m1")
    a.box(180, t + 10, 40, 24, "m3", "m0", "m5", "m1"); a.rect(186, t + 16, 28, 1, "m1"); a.rect(186, t + 19, 28, 1, "m1"); a.rect(188, t + 26, 3, 3, "l3"); a.rect(193, t + 26, 3, 3, "c4")
    # książki (jak na grafice marki)
    for j, (w, c) in enumerate(((44, "c4"), (40, "m5"), (46, "c3"))):
        x, y = 250 - (j % 2) * 2, t - 9 * (3 - j)
        a.box(x, y, w, 9, "m2", "m0", "m4"); a.rect(x + w - 9, y + 2, 7, 5, c)
        a.rect(x + 5, y + 4, 18 - j * 2, 2, "w1")
    # kubek
    a.box(222, t - 12, 5, 8, "m2", "w2"); a.box(208, t - 15, 15, 15, "w1", "m0", "w0", "w3")
    for x, d in ((212, 1), (219, -1)):
        a.rect(x, t - 10, 1, 6, "m1"); a.dot(x + d, t - 10, "m1"); a.dot(x + d, t - 5, "m1")
    # roślina: osobne liście z konturem
    pl = Px(60, 40)
    for ang, ln, c, hi in ((-2.75, 19, "l1", "l2"), (-.4, 19, "l1", "l2"), (-2.25, 23, "l2", "l3"), (-.9, 23, "l2", "l3"), (-1.57, 24, "l2", "l3")):
        lf = Px(60, 40)
        for k in range(ln * 2):
            q = k / ln / 2
            x, y = 30 + math.cos(ang) * ln * q, 38 + math.sin(ang) * ln * q + 7 * q * q * abs(math.cos(ang))
            lf.disc(x, y, .6 + 2.7 * math.sin(min(1, q * 1.05) * math.pi) ** .8, c)
            if q > .15:
                lf.dot(round(x), round(y - 1), hi)
        lf.outline("m0")
        pl.paste(lf, 0, 0)
    a.paste(pl, 87, t - 49)
    a.box(106, t - 12, 22, 12, "m6", "m0", "m7", "m4"); a.rect(104, t - 14, 26, 4, "m0"); a.rect(105, t - 13, 24, 2, "m7")
    # klawiatura
    a.box(144, t - 5, 50, 6, "m4", "m0", "m6")
    for x in range(147, 191, 3):
        a.rect(x, t - 3, 2, 1, "m2")
    return a, belka("m4", "m6", "m2", nity=True)


def term_tel(a):
    """Terminal na telefonie: widać prawie sam szyb, więc w nim stoi szafa z diodami, a nad robotem wisi lampa."""
    f = PH - 16
    q = random.Random(5)
    x, h = C + 6, 184
    a.box(x, f - h, 60, h, "m3", "m0", "m5", "m1")
    for j in range(13):
        y = f - h + 7 + j * 13
        a.rect(x + 5, y, 50, 10, "m1"); a.rect(x + 5, y, 50, 1, "m4")
        for k in range(7):
            a.rect(x + 9 + k * 4, y + 4, 2, 2, q.choice(["l3", "l3", "m4", "l1", "c4"]))
        a.rect(x + 41, y + 3, 10, 1, "m4"); a.rect(x + 41, y + 5, 10, 1, "m4"); a.rect(x + 41, y + 7, 6, 1, "m4")
    for k, c in enumerate(("c4", "l2")):              # kable w górę
        a.rect(x + 14 + k * 5, 0, 2, f - h, c)
    lx, ly = C - 44, f - 150                          # lampa i jej światło
    a.dith(lx - 40, ly + 12, 80, f - ly - 12, "m4", lambda X, Y: .4 * (1 - (Y - ly) / (f - ly)) if abs(X - lx) < 12 + (Y - ly) * .3 else 0)
    a.rect(lx - 1, 0, 2, ly, "m0")
    for j in range(10):
        a.rect(lx - 4 - j, ly + j, 8 + j * 2, 1, "c4" if j < 8 else "c3")
    a.rect(lx - 9, ly + 10, 18, 2, "l3")
    return a


def belka(c, hi, lo, nity=False):
    a = Px(W, 16, c)
    a.rect(0, 0, W, 1, hi); a.rect(0, 1, W, 1, hi); a.rect(0, 11, W, 5, lo); a.rect(0, 15, W, 1, "m0")
    if nity:
        for x in range(6, W, 20):
            a.rect(x, 5, 2, 2, hi); a.dot(x + 1, 6, lo)
    return a


def cien():
    """Cień stropu na ścianie piętra niżej."""
    a = Px(W, 12)
    a.dith(0, 0, W, 12, (10, 13, 20, 90), lambda x, y: .95 - y / 12)
    return a


# ---------------------------------------------------------------- PLAN: papierowa pracownia
def mini(a, x, y, k):
    """Szkic latarni w miniaturze: 1 sama kreska, 2 z kolorem."""
    c = "m3"
    for j in range(4):
        a.rect(x + 5 - j, y + j, 2 + j * 2, 1, "c4")
    a.box(x + 2, y + 4, 8, 6, "w0" if k == 1 else "l3", c)
    if k == 1:
        a.line(x + 3, y + 10, x + 1, y + 22, c); a.line(x + 8, y + 10, x + 10, y + 22, c)
    else:
        for j in range(12):
            w = 6 + j // 3
            a.rect(x + 6 - w // 2, y + 10 + j, w, 1, "c4" if j // 3 % 2 else "w2")
    a.rect(x - 1, y + 22, 14, 1, c)


def plan():
    a = Px(W, PH, "w1")
    f = PH - 16
    for x in range(0, W, 8):
        a.rect(x, 0, 1, f, "E6E4D9" if x % 40 else "D3D0C3")
    for y in range(f % 8, f, 8):
        a.rect(0, y, W, 1, "E6E4D9" if (f - y) % 40 else "D3D0C3")
    # szyb: czysta kartka, na niej powstanie rysunek
    a.rect(C - S, 0, 2 * S, f, "w0")
    for y in range(f % 8, f, 8):
        a.rect(C - S, y, 2 * S, 1, "EFEDE2")
    for x in range(C - S, C + S, 8):
        a.rect(x, 0, 1, f, "EFEDE2")
    a.dith(C - S + 5, 0, 12, f, "w2", lambda x, y: .6 - (x - (C - S)) / 26)
    for x in (C - S, C + S - 5):
        a.rect(x, 0, 5, f, "w3"); a.rect(x, 0, 1, f, "w4"); a.rect(x + 4, 0, 1, f, "w4")
        for y in range(4, f, 8):                 # prowadnice są miarkami
            a.rect(x + 1, y, 3 if y % 40 == 4 else 1, 1, "m3")
    # stół kreślarski
    t = f - 34
    for x0, x1 in ((72, 92), (196, 176)):
        a.line(x0, f - 1, x1, t, "m3", 3)
    a.rect(80, f - 12, 110, 2, "m3")
    for j in range(32):                          # pochylony blat
        a.rect(62 + j // 3, t - 28 + j, 140, 1, "m3" if j in (0, 31) else "w0")
        a.rect(62 + j // 3, t - 28 + j, 2, 1, "m3"); a.rect(200 + j // 3, t - 28 + j, 2, 1, "m3")
    a.rect(64, t + 4, 154, 4, "m4"); a.rect(64, t + 4, 154, 1, "m6")
    for (x0, y0, x1, y1, c) in ((90, 22, 90, 10, "m5"), (90, 10, 106, 4, "m5"), (106, 4, 122, 10, "m5"), (122, 10, 122, 22, "m5"), (82, 22, 132, 22, "m5"),
                                (144, 8, 176, 8, "c4"), (144, 13, 168, 13, "m6"), (144, 18, 172, 18, "m6")):
        a.line(x0 + y0 // 3, t - 28 + y0, x1 + y1 // 3, t - 28 + y1, c)
    a.line(158, t - 6, 180, t - 20, "c4", 2); a.rect(156, t - 6, 3, 3, "m1")      # ołówek
    # lampa na blacie
    a.line(212, t + 3, 224, t - 18, "m2", 2); a.line(224, t - 18, 204, t - 30, "m2", 2); a.disc(224, t - 18, 3, "c4")
    for j in range(9):
        a.rect(198 - j, t - 34 + j, 8 + j * 2, 1, "c4" if j < 7 else "c3")
    a.rect(194, t - 25, 16, 2, "l3")
    # rulony w koszu
    for k, (x, h, c) in enumerate(((271, 46, "w0"), (279, 58, "w2"), (287, 42, "w0"), (295, 52, "c4"))):
        a.box(x, f - h, 9, h, c, "m3"); a.rect(x + 3, f - h + 2, 3, 2, "m3")
    a.box(267, f - 28, 41, 28, "m4", "m1", "m6", "m2")
    for x in range(272, 306, 6):
        a.rect(x, f - 24, 2, 20, "m3")
    # dwa podejścia do tego samego pomysłu przy szybie
    for k, (x, y) in ((1, (268, 172)), (2, (278, 124))):
        a.rect(x + 2, f - y + 2, 32, 34, "w3"); a.box(x, f - y, 32, 34, "w0", "m4"); a.rect(x + 15, f - y - 1, 3, 3, "c4")
        mini(a, x + 10, f - y + 6, k)
    # szkice przypięte po prawej: strona, wideo, dokument, badania
    def pin(x, y, w, h, c="w0"):
        a.rect(x + 2, y + 2, w, h, "w3"); a.box(x, y, w, h, c, "m4"); a.rect(x + w // 2 - 1, y - 1, 3, 3, "c4")
    y = f - 172
    pin(492, y, 40, 34)
    a.rect(495, y + 7, 34, 1, "m5"); a.rect(497, y + 4, 2, 1, "c4"); a.rect(500, y + 4, 2, 1, "m6"); a.rect(497, y + 11, 18, 3, "m4"); a.rect(497, y + 16, 14, 1, "m6"); a.rect(497, y + 19, 14, 1, "m6"); a.rect(497, y + 24, 9, 5, "l2"); a.rect(517, y + 11, 10, 18, "w2")
    pin(540, y + 6, 32, 40)
    for k in range(6):
        a.rect(545, y + 14 + k * 5, (22, 16, 22, 19, 22, 11)[k], 1, "m5")
    pin(498, y + 42, 32, 28, "m2")
    for k in range(7):
        a.rect(510 + k, y + 48 + k, 2, 15 - 2 * k + 1, "l3")
    # szafka z szufladami na rysunki
    a.box(490, f - 60, 104, 60, "w3", "m3", "w0", "w4")
    for j in range(4):
        a.box(494, f - 56 + j * 14, 96, 13, "w2", "w4", "w0"); a.rect(530, f - 51 + j * 14, 16, 2, "m4")
    # globus na szafce
    a.disc(546, f - 78, 13, "m3"); a.disc(546, f - 78, 11.6, "m6")
    for (x, yy, w, h) in ((538, 86, 7, 4), (541, 82, 6, 5), (548, 78, 7, 6), (545, 72, 5, 4), (552, 84, 3, 3)):
        a.rect(x, f - yy, w, h, "l2")
    a.rect(545, f - 65, 3, 3, "m3"); a.rect(539, f - 63, 15, 2, "m3")
    b = belka("w3", "w0", "w4")
    for x in range(0, W, 4):
        b.rect(x, 2, 1, 6 if x % 40 == 0 else 4 if x % 20 == 0 else 2, "m4")
    return a, b


# ---------------------------------------------------------------- BUILD: warsztat
def gear(a, cx, cy, r, n, c, hi, hole, ph=0.):
    for y in range(int(cy - r - 7), int(cy + r + 8)):
        for x in range(int(cx - r - 7), int(cx + r + 8)):
            d = math.hypot(x - cx, y - cy)
            t = (math.atan2(y - cy, x - cx) / (2 * math.pi) * n + ph) % 1
            if d < r or (d < r + 5 and .22 < t < .72):
                if d < r * .28 or (r * .5 < d < r * .76 and (math.atan2(y - cy, x - cx) / math.pi * 2.5 + ph) % 1 > .26):
                    a.dot(x, y, hole)
                else:
                    a.dot(x, y, hi if (x - cx) + (y - cy) < -r * .55 else c)


CUBE = {"r": ("c4", "c6", "c3"), "w": ("w1", "w0", "w3"), "l": ("l3", "l4", "l2")}


def cube(a, x, y, s, k):
    c, hi, lo = CUBE[k]
    a.box(x, y, s, s, c, "m0", hi, lo)


def build():
    a = Px(W, PH, "c2")
    f = PH - 16
    for j, y in enumerate(range(0, f, 8)):
        a.rect(0, y + 7, W, 1, "581020")
        for x in range((j % 2) * 10, W, 20):
            a.rect(x, y, 1, 7, "581020")
            if R.random() < .1:
                a.rect(x + 1, y, 19, 7, "761329")
    shaft(a, 0, f, "c1", "m3", "m5", "m0")
    # koła zębate w ścianie
    gear(a, 62, f - 40, 34, 12, "c1", "c3", "c0")
    gear(a, 114, f - 24, 17, 8, "c3", "c5", "c1", .3)
    # rury
    for x, c, hi in ((560, "m4", "m6"), (576, "m3", "m5")):
        a.rect(x, 0, 9, f - 90, c); a.rect(x + 1, 0, 2, f - 90, hi); a.rect(x + 8, 0, 1, f - 90, "m0")
        for y in range(f - 250, f - 100, 60):
            a.box(x - 2, y, 13, 6, c, "m0", hi)
    # hak suwnicy
    y = f - 196
    a.rect(484, y, 116, 7, "m3"); a.rect(484, y, 116, 1, "m6"); a.rect(484, y + 6, 116, 1, "m0")
    a.box(510, y + 4, 18, 11, "l3", "m0", "l4", "l2"); a.rect(518, y + 15, 2, 40, "m0")
    a.box(513, y + 54, 12, 10, "l3", "m0", "l4", "l2"); a.rect(518, y + 64, 2, 5, "m6")
    for (x, yy, w, h) in ((522, 68, 3, 8), (516, 75, 8, 3), (514, 71, 3, 5)):
        a.rect(x, y + yy, w, h, "m6")
    # piec
    h = 92
    a.box(488, f - h, 74, h, "m2", "m0", "m4", "m1")
    a.box(494, f - h + 6, 62, 12, "m3", "m0", "m5")
    for k in range(3):
        a.rect(499 + k * 7, f - h + 10, 4, 4, ("l3", "l3", "c4")[k])
    a.rect(526, f - h + 10, 24, 4, "m1"); a.rect(526, f - h + 10, 15, 4, "l3")
    a.box(500, f - 66, 50, 42, "c4", "m0")
    a.vgrad(501, f - 65, 48, 40, ["c3", "c4", "c5", "c6", "c7", "FFD9AE"])
    for x in range(506, 549, 7):
        a.rect(x, f - 65, 2, 40, "m1")
    a.rect(494, f - 18, 62, 3, "m4"); a.rect(494, f - 12, 62, 3, "m4")
    # taśmociąg z klockami i ramię, które je podaje
    t = f - 24
    a.box(134, t, 132, 11, "m3", "m0", "m5")
    for x in range(140, 264, 13):
        a.disc(x + .5, t + 5.5, 3.6, "m1"); a.disc(x + .5, t + 5.5, 2, "m6")
    for x in (146, 246):
        a.rect(x, t + 11, 6, 13, "m3"); a.rect(x, t + 11, 1, 13, "m5")
    for x, k in ((146, "r"), (178, "w"), (206, "l"), (238, "r")):
        s = 11 if k == "l" else 15
        cube(a, x, t - s, s, k)
    cube(a, 148, t - 26, 11, "w")
    # tablica z narzędziami przy szybie
    a.box(270, f - 168, 44, 88, "c1", "m0", "c3")
    for x in range(274, 312, 6):
        for y in range(f - 164, f - 84, 6):
            a.dot(x, y, "c2")
    a.rect(281, f - 158, 3, 30, "m6"); a.rect(276, f - 161, 13, 7, "m7"); a.rect(276, f - 161, 13, 1, "w1")              # młotek
    a.rect(300, f - 154, 4, 26, "m6"); a.disc(302, f - 155, 4.8, "m6"); a.rect(301, f - 161, 3, 6, "c1")                  # klucz
    a.rect(276, f - 110, 5, 18, "l3"); a.rect(277, f - 122, 3, 12, "m7")                                                  # śrubokręt
    a.rect(290, f - 118, 18, 3, "m7"); a.rect(290, f - 115, 18, 3, "m5"); a.rect(298, f - 112, 7, 16, "c4"); a.rect(300, f - 109, 3, 10, "c5")   # szpachla
    b = belka("m3", "m5", "m1")
    for x in range(-16, W, 16):                   # pas ostrzegawczy
        for j in range(8):
            b.rect(x + j, 2 + j, 8, 1, "l3")
    b.rect(0, 10, W, 1, "m0")
    return a, b


# ---------------------------------------------------------------- REVIEW: limonkowa kontrola jakości
def review():
    a = Px(W, PH, "l3")
    f = PH - 16
    for y in range(f % 20, f, 20):
        a.rect(0, y, W, 1, "A6EC2F")
    for x in range(0, W, 20):
        a.rect(x, 0, 1, f, "A6EC2F")
    a.rect(0, f - 24, W, 24, "9FE02C"); a.rect(0, f - 25, W, 1, "l2")
    # szyb: jasna ściana kontrolna z podziałką
    a.rect(C - S, 0, 2 * S, f, "D3FF7E")
    for y in range(f % 10, f, 10):
        a.rect(C - S, y, 2 * S, 1, "C4F564")
    for x in (C - S, C + S - 9):
        a.rect(x, 0, 9, f, "m1")
        for y in range(2, f, 4):
            a.rect(x + 2, y, 5 if (y - 2) % 40 == 0 else 3 if (y - 2) % 20 == 0 else 1, 1, "l3")
    # tablica okulistyczna
    top = f - 172
    a.box(490, top, 76, 68, "w1", "m1", "w0", "w3")
    for k, s in enumerate((13, 9, 6, 4)):
        y = top + 8 + (0, 19, 34, 46)[k]
        n = (1, 2, 4, 6)[k]
        g = max(2, s // 2)
        x0 = 528 - (n * s + (n - 1) * g) // 2
        for i in range(n):
            xx = x0 + i * (s + g)
            q = max(1, s // 4)
            o = (i * 7 + k * 3) % 4
            a.rect(xx, y, s, s, "m1")
            if o == 0: a.rect(xx + q, y + q, s - q, s - 2 * q, "w1"); a.rect(xx + q, y + s // 2 - q // 2, s - q, q, "m1")
            if o == 1: a.rect(xx, y + q, s - q, s - 2 * q, "w1"); a.rect(xx, y + s // 2 - q // 2, s - q, q, "m1")
            if o == 2: a.rect(xx + q, y + q, s - 2 * q, s - q, "w1"); a.rect(xx + s // 2 - q // 2, y + q, q, s - q, "m1")
            if o == 3: a.rect(xx + q, y, s - 2 * q, s - q, "w1"); a.rect(xx + s // 2 - q // 2, y, q, s - q, "m1")
    # stół z mikroskopem
    t = f - 38
    a.rect(490, t, 110, 5, "m2"); a.rect(490, t, 110, 1, "m5"); a.rect(498, t + 5, 6, 33, "m2"); a.rect(560, t + 5, 6, 33, "m2")
    a.rect(510, t - 4, 34, 4, "m1"); a.rect(536, t - 34, 6, 30, "m1"); a.rect(516, t - 14, 24, 3, "m1")
    a.line(520, t - 20, 530, t - 44, "m1", 7); a.line(521, t - 22, 530, t - 43, "w1", 3); a.rect(526, t - 50, 9, 5, "c4")
    a.disc(539, t - 24, 5, "c4"); a.disc(539, t - 24, 2, "m1")
    # rząd lup, pod nim paczki gotowe do wysyłki
    a.rect(82, f - 72, 186, 4, "m1")
    for x, r in ((96, 6), (120, 8), (150, 10), (186, 13), (232, 16)):
        a.rect(x, f - 68, 2, 4, "m1")
        cy = f - 64 + r
        a.disc(x + .5, cy, r, "m1"); a.disc(x + .5, cy, r - 2.4, "E9FFB9")
        for j in range(r):
            for i in range(-r, r):
                if math.hypot(i, j - r + r // 2) < r * .55 and i + j < r * .3 and (i + j) % 2:
                    a.dot(x + i, cy - r + j + 3, "w0")
        a.rect(x - 1, cy + r - 1, 4, 5 + r // 4, "c4"); a.rect(x - 1, cy + r - 1, 1, 5 + r // 4, "c6")
    for x, w, h in ((104, 34, 22), (144, 22, 15)):
        a.box(x, f - h, w, h, "w2", "m1", "w0", "w3"); a.rect(x + w // 2 - 2, f - h + 1, 5, h - 2, "c4")
    # miara przy szybie: do niej przykłada się gotowe rzeczy
    a.box(291, f - 104, 16, 104, "w1", "m1", "w0", "w3")
    for y in range(6, 100, 4):
        a.rect(293, f - y, 9 if y % 20 == 6 else 5 if y % 20 == 14 else 3, 1, "m1")
    a.box(284, f - 78, 30, 7, "c4", "m1", "c6", "c3")
    b = belka("m2", "m4", "m1")
    for x in range(10, W, 40):
        b.rect(x, 5, 14, 3, "l3"); b.rect(x, 5, 14, 1, "l4")
    return a, b


# ---------------------------------------------------------------- morze: gotowe
def sea():
    H = 470
    a = Px(W, H, "m0")
    f = H - 44
    hz = f - 34                                   # horyzont
    a.vgrad(0, 60, W, hz - 60, ["m0", "m0", "m1", "m1", "121A30", "18234A", "26305E", "4A3566", "8C3A5C", "c5"])
    cloud(a, 40, hz - 40, 130, "1B2342", "3B3F72"); cloud(a, 210, hz - 62, 70, "151C36", "2C3564"); cloud(a, 470, hz - 48, 110, "1B2342", "3B3F72")
    cloud(a, 130, hz - 12, 70, "6B2F55", "c5")
    # wyspy
    for x0, w, h, c in ((-20, 120, 15, "1A1B38"), (60, 70, 9, "10142A"), (500, 130, 20, "1A1B38"), (560, 60, 12, "10142A")):
        for x in range(w):
            hh = round(h * math.sin(x / w * math.pi) ** .7 + 1.6 * math.sin(x * .7))
            a.rect(x0 + x, hz - max(0, hh), 1, max(0, hh), c)
    # woda: odbicie zorzy, ciemnieje ku dołowi
    a.vgrad(0, hz, W, H - hz, ["4A2F5E", "2A2A56", "1A2142", "141B33", "m2", "m1"])
    for y in range(hz, H):
        t = (y - hz) / (H - hz)
        for _ in range(round(22 - 12 * t)):
            x, w = R.randrange(W), R.randint(3, 6 + round(14 * t))
            a.rect(x, y, w, 1, R.choice(["8C3A5C", "c5", "5A4A86"] if t < .2 else ["3B3F72", "2A2A56", "m4"] if t < .6 else ["m3", "m2", "m4"]))
    a.rect(0, hz, W, 1, "c6")
    # spód warsztatu: kratownica i łańcuchy
    a.rect(0, 0, W, 5, "m3"); a.rect(0, 5, W, 1, "m0"); a.rect(0, 24, W, 5, "m3"); a.rect(0, 24, W, 1, "m5"); a.rect(0, 28, W, 2, "m0")
    for x in range(-12, W, 24):
        a.line(x, 5, x + 12, 24, "m4", 2); a.line(x + 12, 24, x + 24, 5, "m3", 2)
    for x, l in ((40, 44), (66, 26), (268, 34), (512, 52), (540, 24)):
        for y in range(30, 30 + l, 4):
            a.rect(x, y, 2, 3, "m4" if y % 8 else "m5")
        a.rect(x - 1, 30 + l, 4, 3, "c4")
    return a


def skala():
    """Skała latarni, pomost i fale: warstwa przed windą, ostatnie 60 pikseli świata."""
    H = 60
    a = Px(W, H)
    top = 16                                       # poziom platformy (44 od dołu)
    prof = {}
    for x in range(C - 118, C + 112):
        d = abs(x - C - 2) / 112
        y = top + (0 if d < .74 else round(((d - .74) / .26) ** 1.4 * 30))
        y += (R.randint(0, 1) if d > .74 else 0)
        prof[x] = y
        a.rect(x, y, 1, H - y, "m3")
    for x, y in prof.items():                      # faktura: bryły z jasną górą
        a.rect(x, y, 1, 2, "m7" if abs(x - C) < 84 else "m6"); a.rect(x, y + 2, 1, 1, "m5")
    for _ in range(70):
        x, y = R.randrange(C - 112, C + 100), R.randrange(top + 4, H - 6)
        if y > prof.get(x, 99) + 3 and y > prof.get(x + 12, 99) + 3:
            w, h = R.randint(8, 18), R.randint(4, 8)
            a.rect(x, y, w, h, R.choice(["m4", "m3", "2B3446"])); a.rect(x, y, w, 1, "m5"); a.rect(x, y + h - 1, w, 1, "m2"); a.rect(x + w - 1, y, 1, h, "m2")
    im = a.im.load()
    for x in range(W):                             # obcięcie do profilu
        for y in range(H):
            if y < prof.get(x, 99):
                im[x, y] = (0, 0, 0, 0)
    # pomost w lewo i słupki
    for x in range(C - 196, C - 84, 28):
        a.rect(x, top + 8, 5, 40, "4A2A25"); a.rect(x, top + 8, 1, 40, "7A4A38"); a.rect(x + 4, top + 8, 1, 40, "m0")
    a.rect(C - 204, top + 5, 122, 5, "7A4A38"); a.rect(C - 204, top + 5, 122, 1, "B9805C"); a.rect(C - 204, top + 9, 122, 1, "2A1518")
    for x in range(C - 204, C - 82, 9):
        a.rect(x, top + 5, 1, 4, "4A2A25")
    a.rect(C - 200, top - 4, 3, 10, "4A2A25"); a.rect(C - 200, top - 4, 3, 2, "c4")
    # fale
    for k, (y0, c, hi, am) in enumerate(((38, "1A2142", "m6", 1.6), (46, "m2", "m6", 2.), (53, "m1", "m4", 1.6))):
        for x in range(W):
            y = y0 + round(am * math.sin(x / (9 + k * 3) + k * 2) + math.sin(x / 23. + k))
            a.rect(x, y, 1, H - y, c)
            if math.sin(x / (9 + k * 3) + k * 2 - .9) > .1:
                a.dot(x, y, hi)
    for x in range(C - 122, C + 118):              # piana przy skale
        y = 38 + round(1.6 * math.sin(x / 9) + math.sin(x / 23.))
        if (x * 7) % 11 < 7:
            a.rect(x, y - 1, 1, 1 + (x * 5) % 2, "w1")
    return a


# ---------------------------------------------------------------- napisy pięter (krój z nagłówka marki)
GL = {
    "P": ["#######.", "########", "###..###", "###..###", "########", "#######.", "###.....", "###.....", "###....."],
    "L": ["###....", "###....", "###....", "###....", "###....", "###....", "###....", "#######", "#######"],
    "A": ["..####..", ".######.", "###..###", "###..###", "########", "########", "###..###", "###..###", "###..###"],
    "N": ["###..###", "####.###", "########", "########", "########", "###.####", "###..###", "###..###", "###..###"],
    "B": ["#######.", "########", "###..###", "#######.", "########", "###..###", "###..###", "########", "#######."],
    "U": ["###..###"] * 7 + ["########", ".######."],
    "I": ["###"] * 9,
    "D": ["#######.", "########", "###..###", "###..###", "###..###", "###..###", "###..###", "########", "#######."],
    "R": ["#######.", "########", "###..###", "###..###", "#######.", "########", "###..###", "###..###", "###..###"],
    "E": ["#######", "#######", "###....", "######.", "######.", "###....", "###....", "#######", "#######"],
    "V": ["###..###"] * 6 + [".######.", "..####..", "...##..."],
    "W": ["###...###"] * 2 + ["###.#.###"] * 3 + ["#########", "#########", ".###.###.", ".##...##."],
}


def napis(word, color):
    x, rects = 0, []
    for ch in word:
        for j, row in enumerate(GL[ch]):
            i = 0
            while i < len(row):
                if row[i] == "#":
                    n = i
                    while n < len(row) and row[n] == "#":
                        n += 1
                    rects.append(f"M{x + i} {j}h{n - i}v1h-{n - i}z")
                    i = n
                else:
                    i += 1
        x += len(GL[ch][0]) + 1
    svg = (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {x - 1} 9" shape-rendering="crispEdges"><title>{word}</title>'
           f'<path fill="{color}" d="{"".join(rects)}"/></svg>\n')
    open(f"{OUT}/{word.lower()}.svg", "w").write(svg)
    return x - 1


IK = {
    "dokument": ["#########...", "#########.#.", "##.....##.##", "##.....#####", "##.....#####", "##........##", "##.#####..##", "##........##", "##.######.##",
                 "##........##", "##.####...##", "##........##", "############", "############"],
    "kod": ["......................", "....##......##....##..", "...##.......##.....##.", "..##.......##.......##", ".##........##........#", "##........##.........#", "##........##........##"],
    "oko": ["......######......", "...####....####...", "..##...####...##..", ".##...######...##.", "##....######....##", "##....######....##", ".##...######...##.",
            "..##...####...##..", "...####....####...", "......######......"],
}
IK["kod"] = ["....##......##..##....", "...###.....###..###...", "..###......##....###..", ".###......###.....###.", "###.......##.......###", "###......###.......###",
             ".###.....##.......###.", "..###...###......###..", "...###..##......###...", "....##..##......##...."]


def ikona(name):
    rows = IK[name]
    d = "".join(f"M{i} {j}h1v1h-1z" for j, r in enumerate(rows) for i, c in enumerate(r) if c == "#")
    open(f"{OUT}/{name}.svg", "w").write(f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {len(rows[0])} {len(rows)}" shape-rendering="crispEdges"><path fill="KOL" d="{d}"/></svg>\n'
                                         .replace("KOL", {"dokument": "#D4213D", "kod": "#B8FF3D", "oko": "#98162C"}[name]))
    print(name, len(rows[0]), len(rows))


def save(a, name):
    im = a.im if isinstance(a, Px) else a
    im.save(f"{OUT}/{name}.webp", lossless=True, quality=100, method=6)
    print(name, im.size, os.path.getsize(f"{OUT}/{name}.webp"))


def atlas():
    r = po.robot()
    head, body, bare = po.split(r)
    t, mat = po.latarnia()
    ink, ex = po.rysunek(mat)
    up, gu = po.arm(((7, 50), (19, 47), (25, 27)))
    out, go = po.arm(((7, 31), (18, 33), (30, 26)))
    parts = dict(head=head.im.crop((0, 0, 56, 43)), body=body.im.crop((0, 43, 56, 91)), bare=bare.im.crop((0, 43, 56, 91)),
                 up=up.im, out=out.im, tower=t.im, ink=ink.im, extra=ex.im)
    x, pos = 0, {}
    im = Image.new("RGBA", (sum(p.width for p in parts.values()), max(p.height for p in parts.values())))
    for k, p in parts.items():
        im.paste(p, (x, 0))
        pos[k] = [x, 0, p.width, p.height]
        x += p.width
    save(im, "atlas")
    print(json.dumps(pos), "dłoń w górze", gu, "dłoń w bok", go)


if __name__ == "__main__":
    os.makedirs(OUT, exist_ok=True)
    save(hero(), "dach-tlo"); save(dach(), "dach-przod")
    for n, fn in (("terminal", term), ("plan", plan), ("build", build), ("review", review)):
        a, b = fn()
        save(a, f"{n}-tlo"); save(b, f"{n}-przod")
        if n == "terminal":
            save(term_tel(a), "terminal-tlo-tel")
    save(cien(), "cien")
    save(sea(), "morze-tlo"); save(skala(), "morze-przod")
    for w, c in (("PLAN", "#0E121A"), ("BUILD", "#F2F1E8"), ("REVIEW", "#0E121A")):
        print(w, napis(w, c))
    for n in IK:
        ikona(n)
    atlas()
