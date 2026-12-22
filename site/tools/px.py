"""Drobne narzędzia do rysowania pikseli: płótno RGBA, linie, dithering Bayera, obrys."""
from PIL import Image

BAYER = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]]


def rgb(h):
    h = h.lstrip("#")
    return tuple(int(h[i:i + 2], 16) for i in (0, 2, 4)) + (255,)


# paleta marki: Midnight, Warm White, crimson, Circuit i ich odcienie
P = {k: rgb(v) for k, v in dict(
    m0="0A0D14", m1="0E121A", m2="171D29", m3="232B3B", m4="343D50", m5="525C72", m6="747D90", m7="A7AEBE",
    w0="FFFDF4", w1="F2F1E8", w2="DEDBCD", w3="C2BDAC", w4="9A9484",
    c0="24090F", c1="3D0D19", c2="6A1024", c3="98162C", c4="D4213D", c5="EE4457", c6="FF7E6B", c7="FFB58F",
    l0="2B4210", l1="5C8518", l2="8FCB26", l3="B8FF3D", l4="E2FF9E",
).items()}


def col(c):
    return P[c] if isinstance(c, str) and c in P else rgb(c) if isinstance(c, str) else c


class Px:
    def __init__(self, w, h, fill=None):
        self.w, self.h = w, h
        self.im = Image.new("RGBA", (w, h), col(fill) if fill else (0, 0, 0, 0))
        self.p = self.im.load()

    def dot(self, x, y, c):
        if 0 <= x < self.w and 0 <= y < self.h:
            self.p[x, y] = col(c)

    def get(self, x, y):
        return self.p[x, y] if 0 <= x < self.w and 0 <= y < self.h else (0, 0, 0, 0)

    def rect(self, x, y, w, h, c):
        c = col(c)
        for j in range(max(0, y), min(self.h, y + h)):
            for i in range(max(0, x), min(self.w, x + w)):
                self.p[i, j] = c

    def box(self, x, y, w, h, c, line="m1", hi=None, lo=None):
        """Prostokąt z konturem, jasną górą i ciemnym dołem."""
        self.rect(x, y, w, h, line)
        self.rect(x + 1, y + 1, w - 2, h - 2, c)
        if hi:
            self.rect(x + 1, y + 1, w - 2, 1, hi)
            self.rect(x + 1, y + 1, 1, h - 2, hi)
        if lo:
            self.rect(x + 1, y + h - 2, w - 2, 1, lo)
            self.rect(x + w - 2, y + 1, 1, h - 2, lo)

    def dith(self, x, y, w, h, c, lvl):
        """Wypełnienie wzorem Bayera: lvl 0..1 to gęstość."""
        c = col(c)
        for j in range(max(0, y), min(self.h, y + h)):
            for i in range(max(0, x), min(self.w, x + w)):
                v = lvl(i, j) if callable(lvl) else lvl
                if v * 16 > BAYER[j & 3][i & 3] + .5:
                    self.p[i, j] = c

    def vgrad(self, x, y, w, h, cols):
        """Pionowe przejście kolorów, każde ditherowane."""
        n = len(cols) - 1
        cs = [col(c) for c in cols]
        for j in range(max(0, y), min(self.h, y + h)):
            t = (j - y) / max(1, h - 1) * n
            k = min(n - 1, int(t))
            f = t - k
            for i in range(max(0, x), min(self.w, x + w)):
                self.p[i, j] = cs[k + 1] if f * 16 > BAYER[j & 3][i & 3] + .5 else cs[k]

    def line(self, x0, y0, x1, y1, c, t=1):
        dx, dy = abs(x1 - x0), -abs(y1 - y0)
        sx, sy = 1 if x0 < x1 else -1, 1 if y0 < y1 else -1
        e = dx + dy
        while True:
            self.rect(x0 - t // 2, y0 - t // 2, t, t, c)
            if x0 == x1 and y0 == y1:
                return
            e2 = 2 * e
            if e2 >= dy:
                e += dy
                x0 += sx
            if e2 <= dx:
                e += dx
                y0 += sy

    def disc(self, cx, cy, r, c, r0=0):
        for j in range(int(cy - r) - 1, int(cy + r) + 2):
            for i in range(int(cx - r) - 1, int(cx + r) + 2):
                d = ((i - cx) ** 2 + (j - cy) ** 2) ** .5
                if r0 <= d <= r:
                    self.dot(i, j, c)

    def bitmap(self, x, y, rows, pal, s=1):
        for j, row in enumerate(rows):
            for i, ch in enumerate(row):
                if ch in pal:
                    self.rect(x + i * s, y + j * s, s, s, pal[ch])

    def paste(self, o, x, y):
        self.im.alpha_composite(o.im if isinstance(o, Px) else o, (x, y))
        self.p = self.im.load()

    def outline(self, c="m0"):
        c = col(c)
        src = self.im.copy().load()
        for y in range(self.h):
            for x in range(self.w):
                if src[x, y][3] == 0 and any(
                        0 <= x + a < self.w and 0 <= y + b < self.h and src[x + a, y + b][3] for a, b in ((1, 0), (-1, 0), (0, 1), (0, -1))):
                    self.p[x, y] = c
