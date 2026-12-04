#!/usr/bin/env python3
"""Tor koloru Wideografa: pomiar, korekcja, dopasowanie ujęć, look, wykończenie, arkusz przed/po i scopes.

    kolor.py pomiar <plik> [--od 2 --do 6] [--klatek 6]             # liczby klatek (JSON)
    kolor.py auto <plik> [--od --do] [--grade g.json] [-o auto.json]  # korekcja z pomiaru, liczby przed i po
    kolor.py dopasuj <wzorcowe> <ujecie>… [--sila 0.7] [-o katalog]  # ujęcia do ujęcia bohatera
    kolor.py look lista                                              # biblioteka looków i „do czego”
    kolor.py look <nazwa> [--sila 0.35] [--grade g.json] [-o g.json]  # dopisz look do grade'u
    kolor.py look wypiecz                                           # przepisy looki/*.json → looki/*.cube
    kolor.py naucz <wzorzec> --nazwa moj-look [--zrodlo surowe] [--para] [-o katalog]
    kolor.py naloz <plik> --grade g.json -o wynik.mp4 [--od --do]    # grade → plik (eksport jak w edytorze)
    kolor.py arkusz <plik>… (--grade g.json | --auto | --look nazwa [--sila]) -o arkusz.jpg [--chwila 2.5]
    kolor.py scopes <plik> [--chwila 2.5] [--grade g.json] -o scopes.png  # klatka, waveform, parade, wektoroskop
    kolor.py lut --grade g.json -o grade.cube|grade.png              # LUT 3D grade'u (.cube albo pasek PNG)

Grade to jeden słownik JSON (pola i zakresy: edytor.KOLOR_*, skill `kolor`); część punktowa idzie do jednego
LUT 3D (edytor.kolor_lut), wykończenie osobnymi filtrami po nim (edytor.kolor_filter), tak samo w eksporcie
edytora HQ, w `naloz` i w arkuszu. Pomiar, auto, dopasuj i naucz liczą w numpy (Python narzędzi z obrazu);
naloz, scopes i lut działają w każdym Pythonie. Każde wywołanie ffmpeg ma najwyżej JARVO_KOLOR_WATKI wątków (2).
"""

from __future__ import annotations

import argparse
import json
import math
import os
import subprocess
import sys
import time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import wideo_lib as wl  # noqa: E402

ed = wl.ed
try:
    import numpy as np
except ImportError:          # Python bez numpy (Hermes): naloz, scopes i lut działają, pomiar nie
    np = None

LOOKI = HERE / "looki"
WATKI = os.environ.get("JARVO_KOLOR_WATKI", "2")
FF_LIMIT = ["-threads", WATKI, "-filter_threads", WATKI, "-filter_complex_threads", WATKI]
BOK = 480                     # dłuższy bok klatek pomiaru
KLATEK = 6
# Progi (te same w auto, w kontroli koloru qa_wideo.py i w skillu `kolor`).
PROGI = {
    "przepalenia": 2.0,             # % kadru z kanałem ≥ 0,985 (zgubione światła)
    "czernie": 5.0,                 # % kadru z jasnością ≤ 0,02 (zalane czernie; noc może mieć więcej)
    "jasnosc": (0.36, 0.55),        # mediana jasności zwykłej sceny (0…1 po gammie)
    "noc": (0.22, 0.55),            # scena nocna: mediana < 0,22 i p90 < 0,55 (zostaje w dolnej 1/3)
    "noc_jasnosc": (0.06, 0.30),    # mediana jasności sceny nocnej: rozjaśniamy tylko głęboką czerń, do 1/3
    "twarz": (0.40, 0.70),          # mediana jasności skóry twarzy
    "kontrast": (0.45, 0.85),       # p90 − p10 zwykłej sceny
    "dominanta": 4.0,               # odchylenie szarości od neutralnej (Lab a, b), od którego korygujemy
    "nasycenie": (14.0, 45.0),      # średnia chroma Lab
    "kolec": 75.0,                  # chroma Lab p95: nasycony kolec
    "skora_odcien": (105.0, 138.0),  # ° wektoroskopu, linia skóry 123°
    "skok_jasnosci": 0.12,          # różnica mediany jasności sąsiednich ujęć
    "skok_barwy": 6.0,              # różnica średniej barwy (Lab a, b) sąsiednich ujęć
}
EV_MAX = 0.7                  # małe ruchy: najwyżej 0,7 EV na krok auto (8 bit z telefonu: pasy przy mocnym pchnięciu)
SRODEK_MIN = 0.75             # małe ruchy: środek (CDL power) najwyżej do 0,75 na krok auto
ZYSK_MAX = 0.15               # balans: zysk kanału 0,85…1,15
KONTRAST_MAX = 0.15           # kontrast w auto i dopasowaniu: nachylenie CDL 0,85…1,15 wokół szarości 18%
SZAROSC_18 = 0.49             # szarość 18% po gammie 2,4: punkt obrotu kontrastu
SKORA_LINIA = 123.0


def _np():
    if np is None:
        raise SystemExit("ten Python nie ma numpy: uruchom kolor.py Pythonem narzędzi (@@PY@@ w skillu)")
    return np


def ffmpeg() -> str:
    return wl.need("ffmpeg")


# ------------------------------------------------------------------ grade z pliku

def wczytaj_grade(s: str | None) -> dict:
    """--grade: plik JSON albo JSON w argumencie; {"grade": {…}} (wynik auto) też."""
    if not s:
        return {}
    p = Path(s)
    d = json.loads(p.read_text(encoding="utf-8")) if p.is_file() else json.loads(s)
    if isinstance(d, dict) and isinstance(d.get("grade"), dict):
        d = d["grade"]
    return ed.kolor_norm(d) or {}


# ------------------------------------------------------------------ klatki

def rozmiar(w: int, h: int, bok: int = BOK) -> tuple[int, int]:
    k = bok / max(w, h)
    return max(2, wl.even(w * k)), max(2, wl.even(h * k))


def chwile(src: Path, od: float | None, do: float | None, n: int) -> list[float]:
    dur = wl.probe(src)["duration"] or 0.0
    a = max(0.0, od or 0.0)
    b = min(dur, do) if do else dur
    if b - a < 0.05:
        return [a]
    return [round(a + (b - a) * (i + 0.5) / n, 3) for i in range(n)]


def klatka_rgb(src: Path, t: float, w: int, h: int, grade: dict | None = None) -> bytes:
    """Jedna klatka RGB 16 bit (rgb48le) w×h po wejściu i grade (ten sam łańcuch co eksport)."""
    v = wl.probe(src)["video"] or {}
    vf = ",".join(x for x in (f"scale={w}:{h}:flags=area", ed.kolor_lancuch(grade, v.get("sdr") or "", min(w, h)),
                              "format=rgb48le") if x)
    r = subprocess.run([ffmpeg(), "-nostdin", "-hide_banner", "-loglevel", "error", *FF_LIMIT, "-ss", f"{t:.3f}",
                        "-i", str(src), "-frames:v", "1", "-vf", vf, "-f", "rawvideo", "-"], capture_output=True)
    if r.returncode or len(r.stdout) < w * h * 6:
        raise SystemExit(f"{src.name} @ {t:.2f} s: ffmpeg nie dał klatki ({r.stderr.decode(errors='replace')[-300:]})")
    return r.stdout[:w * h * 6]


def klatki(src: Path, ts: list[float], bok: int = BOK, grade: dict | None = None) -> list:
    """Klatki jako numpy float32 h×w×3 (0…1)."""
    _np()
    v = wl.probe(src)["video"] or {}
    w, h = rozmiar(v["width"], v["height"], bok)
    return [np.frombuffer(klatka_rgb(src, t, w, h, grade), np.uint16).reshape(h, w, 3).astype(np.float32) / 65535
            for t in ts]


# ------------------------------------------------------------------ tablica w numpy (pętle auto, bez ffmpeg)

def tablica(grade: dict | None):
    lut = ed.kolor_lut(grade)
    if lut is None:
        return None
    n = ed.KOLOR_LUT_N
    return np.asarray(lut, np.float32).reshape(n, n, n, 3)          # [b][g][r]


def zastosuj(tab, img):
    """Tablica 3D na obrazie h×w×3, interpolacja tetrahedralna (jak lut3d interp=tetrahedral)."""
    if tab is None:
        return img
    n = tab.shape[0]
    x = np.clip(img.reshape(-1, 3), 0, 1) * (n - 1)
    i = np.minimum(x.astype(np.int32), n - 2)
    f = x - i
    o = np.argsort(-f, axis=1)
    fs = np.take_along_axis(f, o, 1)
    e1 = np.zeros_like(i)
    np.put_along_axis(e1, o[:, :1], 1, 1)
    e2 = e1.copy()
    np.put_along_axis(e2, o[:, 1:2], 1, 1)

    def c(v):
        return tab[v[:, 2], v[:, 1], v[:, 0]]
    out = ((1 - fs[:, :1]) * c(i) + (fs[:, :1] - fs[:, 1:2]) * c(i + e1) + (fs[:, 1:2] - fs[:, 2:]) * c(i + e2)
           + fs[:, 2:] * c(i + 1))
    return out.reshape(img.shape).astype(np.float32)


# ------------------------------------------------------------------ pomiar

def _lab(rgb):
    """RGB 0…1 (sRGB) → Lab D65, tablica N×3."""
    lin = np.where(rgb <= 0.04045, rgb / 12.92, ((rgb + 0.055) / 1.055) ** 2.4)
    m = np.array([[0.4124, 0.3576, 0.1805], [0.2126, 0.7152, 0.0722], [0.0193, 0.1192, 0.9505]], np.float32)
    xyz = lin @ m.T / np.array([0.95047, 1.0, 1.08883], np.float32)
    f = np.where(xyz > 0.008856, np.cbrt(xyz), 7.787 * xyz + 16 / 116)
    return np.stack([116 * f[:, 1] - 16, 500 * (f[:, 0] - f[:, 1]), 200 * (f[:, 1] - f[:, 2])], 1)


def _y(rgb):
    return rgb[..., 0] * 0.2126 + rgb[..., 1] * 0.7152 + rgb[..., 2] * 0.0722


def _wektoroskop(rgb) -> float:
    """Kąt na wektoroskopie BT.709 (° od osi Cb w stronę Cr) średniej barwy: linia skóry 123°."""
    y = _y(rgb)
    cb, cr = float(np.median((rgb[:, 2] - y) / 1.8556)), float(np.median((rgb[:, 0] - y) / 1.5748))
    return round(math.degrees(math.atan2(cr, cb)) % 360, 1)


def _hsv_np(rgb):
    mx, mn = rgb.max(1), rgb.min(1)
    c = mx - mn
    s = np.where(mx > 0, c / np.maximum(mx, 1e-6), 0)
    r, g, b = rgb[:, 0], rgb[:, 1], rgb[:, 2]
    cc = np.maximum(c, 1e-6)
    h = np.where(mx == r, ((g - b) / cc) % 6, np.where(mx == g, (b - r) / cc + 2, (r - g) / cc + 4)) * 60
    return np.where(c > 1e-6, h, 0), s, mx


def piksele_skory(img, twarze: list | None):
    """Piksele skóry z wnętrza ramek twarzy (środek policzków i czoła, bez brody i tła), z barwą w paśmie skóry."""
    if not twarze:
        return None
    h, w, _ = img.shape
    zbior = []
    for f in twarze:
        x0, y0, x1, y1 = f[:4]
        bw, bh = x1 - x0, y1 - y0
        a, b = int((x0 + 0.25 * bw) * w), int((x0 + 0.75 * bw) * w)
        c, d = int((y0 + 0.25 * bh) * h), int((y0 + 0.65 * bh) * h)
        if b - a >= 3 and d - c >= 3:
            zbior.append(img[max(0, c):min(h, d), max(0, a):min(w, b)].reshape(-1, 3))
    if not zbior:
        return None
    px = np.concatenate(zbior)
    hh, s, v = _hsv_np(px)
    ok = (((hh < 55) | (hh > 340)) & (s > 0.08) & (s < 0.8) & (v > 0.12))
    return px[ok] if ok.sum() >= 30 else None


def pomiar(frames: list, twarze: list | None = None) -> dict:
    """Liczby klatek: jasność (mediana, p10, p90 po gammie, 0…1), kontrast p90 − p10, % przepaleń i zalanych czerni,
    dominanta szarości (Lab a, b obszarów prawie neutralnych), nasycenie (średnia i p95 chroma Lab), a gdy są
    twarze (lista ramek na klatkę): skóra (kąt wektoroskopu, jasność, nasycenie)."""
    px = np.concatenate([f.reshape(-1, 3) for f in frames])
    y = _y(px)
    lab = _lab(px)
    chroma = np.hypot(lab[:, 1], lab[:, 2])
    neutral = _neutralne(y, chroma)
    a, b = (float(lab[neutral, 1].mean()), float(lab[neutral, 2].mean())) if neutral.any() else (0.0, 0.0)
    out = {"jasnosc": round(float(np.median(y)), 3), "p10": round(float(np.percentile(y, 10)), 3),
           "p90": round(float(np.percentile(y, 90)), 3)}
    out["kontrast"] = round(out["p90"] - out["p10"], 3)
    out["przepalenia"] = round(float((px.max(1) >= 0.985).mean() * 100), 2)
    out["czernie"] = round(float((y <= 0.02).mean() * 100), 2)
    out.update(a=round(a, 2), b=round(b, 2), dominanta=round(math.hypot(a, b), 2),
               nasycenie=round(float(chroma.mean()), 1), nasycenie_p95=round(float(np.percentile(chroma, 95)), 1))
    skora = None
    if twarze:
        zb = [p for f, t in zip(frames, twarze) if (p := piksele_skory(f, t)) is not None]
        if zb:
            sp = np.concatenate(zb)
            sl = _lab(sp)
            skora = {"odcien": _wektoroskop(sp), "jasnosc": round(float(np.median(_y(sp))), 3),
                     "nasycenie": round(float(np.median(np.hypot(sl[:, 1], sl[:, 2]))), 1)}
    out["skora"] = skora
    out["noc"] = bool(out["jasnosc"] < PROGI["noc"][0] and out["p90"] < PROGI["noc"][1])
    out["klatek"] = len(frames)
    return out


def twarze_z_uwaga(frames: list, pobierz: bool = True) -> tuple[list | None, str | None]:
    """(ramki twarzy 0…1 na każdej klatce albo None, gdy twarzy nie ma, uwaga) przez YuNet z twarze.py. Uwaga mówi,
    czemu skóra nie mogła być zmierzona: brak modelu (bez `pobierz` nie ściągamy go), brak onnxruntime, błąd
    pobrania; None = model działał."""
    try:
        import twarze  # noqa: PLC0415
        if not pobierz and not (twarze.katalog_modeli() / twarze.MODEL_PLIK).is_file():
            return None, "brak modelu twarzy (`twarze.py model`)"
        det = twarze.Detektor()
    except (Exception, SystemExit) as exc:  # noqa: BLE001  (pomiar działa dalej, bez skóry)
        return None, f"bez wykrywania twarzy ({type(exc).__name__}: {exc})"
    out = []
    try:
        for f in frames:
            h, w, _ = f.shape
            if max(w, h) > twarze.BOK:          # detektor bierze klatkę o dłuższym boku ≤ 640: większą zmniejszamy
                nw, nh = twarze.rozmiar(w, h)   # (ramki wracają w 0…1, więc pasują do klatki w pełnym rozmiarze)
                f = f[np.arange(nh) * h // nh][:, np.arange(nw) * w // nw]
                h, w = nh, nw
            rgb = (np.clip(f, 0, 1) * 255 + 0.5).astype(np.uint8).tobytes()
            out.append([t[:4] for t in det.twarze(rgb, w, h) if t[4] >= 0.7])
    except Exception as exc:  # noqa: BLE001  (pomiar działa dalej, bez skóry, z uwagą w wyniku)
        return None, f"bez wykrywania twarzy ({type(exc).__name__}: {exc})"
    return (out if any(out) else None), None


# ------------------------------------------------------------------ auto

def _po(frames, grade):
    tab = tablica(grade)
    return [zastosuj(tab, f) for f in frames]


def _odleglosc(v: float, lo: float, hi: float) -> float:
    return lo - v if v < lo else v - hi if v > hi else 0.0


def _neutralne(y, chroma):
    """Obszary prawie neutralne: środek jasności i 30% najmniej nasyconych pikseli (próg idzie za dominantą, więc
    szarość z mocną dominantą nadal się łapie)."""
    srodek = (y > 0.12) & (y < 0.92)
    if srodek.sum() < 100:
        srodek = (y > 0.02) & (y < 0.98)
    if not srodek.any():
        return srodek
    return srodek & (chroma <= np.percentile(chroma[srodek], 30))


def _kontrast(g: dict, k: float) -> dict:
    """Kontrast `k` wokół szarości 18% złożony z kołami CDL grade'u (slope ×k, offset tak, by szarość stała)."""
    sl, of = g.get("swiatla") or [1.0, 1.0, 1.0], g.get("cienie") or [0.0, 0.0, 0.0]
    return {"swiatla": [round(k * s, 4) for s in sl], "cienie": [round(k * o + SZAROSC_18 * (1 - k), 4) for o in of]}


def _balans_zysk(frames, sila: float) -> list[float]:
    """Zysk R, G, B (światło liniowe, gamma 2,4 jak tablica) sprowadzający prawie neutralne obszary do szarości;
    jasność zostaje, `sila` 0…1, zysk w 1 ± ZYSK_MAX."""
    px = np.concatenate([f.reshape(-1, 3) for f in frames])
    y = _y(px)
    lab = _lab(px)
    m = _neutralne(y, np.hypot(lab[:, 1], lab[:, 2]))
    lin = (px[m] ** 2.4).mean(0)
    z = lin[1] / np.maximum(lin, 1e-6)
    z = z / (0.2126 * z[0] + 0.7152 * z[1] + 0.0722 * z[2])
    z = 1 + (z - 1) * sila
    return [round(float(min(1 + ZYSK_MAX, max(1 - ZYSK_MAX, v))), 4) for v in z]


def auto(frames: list, twarze: list | None = None, baza: dict | None = None) -> dict:
    """Korekcja z pomiaru, zachowawcza i krokami w stałej kolejności (ekspozycja → balans → kontrast → gęstość).
    Każdy krok zostaje tylko, gdy poprawia swoją liczbę i nie psuje innych (przepalenia, czernie, skóra):
    zmiana bez lepszej liczby wraca. Scena nocna nie jest rozciągana ani centrowana, zamierzone ciepło zostaje
    w 70%. Wynik: grade (z `baza`), liczby przed i po oraz decyzja każdego kroku."""
    g = dict(baza or {})
    m0 = pomiar(_po(frames, ed.kolor_norm(g)), twarze)
    kroki = []

    def probuj(nazwa: str, zmiana: dict, liczba, lepiej) -> None:
        nonlocal g, m
        nowy = ed.kolor_norm({**g, **zmiana}) or {}
        mn = pomiar(_po(frames, nowy), twarze)
        skora_ok = (not (m.get("skora") and mn.get("skora"))
                    or _odleglosc(mn["skora"]["odcien"], *PROGI["skora_odcien"])
                    <= _odleglosc(m["skora"]["odcien"], *PROGI["skora_odcien"]) + 1)
        ok = (lepiej(liczba(m), liczba(mn)) and skora_ok and mn["przepalenia"] <= m["przepalenia"] + 1.0
              and mn["czernie"] <= m["czernie"] + 1.0)
        kroki.append({"krok": nazwa, "zmiana": zmiana, "przed": liczba(m), "po": liczba(mn),
                      "decyzja": "zostaje" if ok else "wraca"})
        if ok:
            g, m = nowy, mn

    m = m0
    noc = m0["noc"]
    # 1. ekspozycja: twarz, gdy jest, inaczej mediana; noc tylko z głębokiej czerni
    if m.get("skora"):
        lo, hi = PROGI["twarz"]
        ref, cel = m["skora"]["jasnosc"], lo + 0.04 if m["skora"]["jasnosc"] < lo else hi - 0.04
        liczba = lambda x: _odleglosc((x.get("skora") or {}).get("jasnosc", 0), lo, hi)  # noqa: E731
    else:
        lo, hi = PROGI["noc_jasnosc"] if noc else PROGI["jasnosc"]
        ref, cel = m["jasnosc"], lo + 0.02 if m["jasnosc"] < lo else hi - 0.02
        liczba = lambda x: _odleglosc(x["jasnosc"], lo, hi)  # noqa: E731
    if _odleglosc(ref, lo, hi) > 0 and ref > 0.01:
        ev = max(-EV_MAX, min(EV_MAX, 2.4 * math.log2(cel / ref)))
        if ev > 0 and m["p90"] > 0:
            ev = min(ev, max(0.0, 2.4 * math.log2(0.95 / m["p90"])) + 0.3)     # światła mają zapas (miękkie ramię)
        if abs(ev) >= 0.05:
            probuj("ekspozycja", {"ekspozycja": round((g.get("ekspozycja") or 0) + ev, 2)}, liczba,
                   lambda a, b: b < a - 0.005)
    # 1b. twarz nadal w cieniu (ekspozycja wróciła przez światła): środek w górę (CDL power), biel i czerń stoją
    sk = (m.get("skora") or {}).get("jasnosc")
    if sk is not None and 0.02 < sk < PROGI["twarz"][0]:
        lo, hi = PROGI["twarz"]
        p = max(SRODEK_MIN, math.log(lo + 0.02) / math.log(sk))
        stary = g.get("srodek") or [1.0, 1.0, 1.0]
        probuj("srodek", {"srodek": [round(s * p, 4) for s in stary]},
               lambda x: _odleglosc((x.get("skora") or {}).get("jasnosc", 0), lo, hi), lambda a, b: b < a - 0.005)
    # 2. balans: wzmocnienie kanałów, nie przesunięcie; noc bez centrowania, ciepło w 30%
    if m["dominanta"] > PROGI["dominanta"] and not noc:
        cieplo = m["b"] > 4 and m["b"] > 2 * abs(m["a"])
        z = _balans_zysk(_po(frames, g), 0.3 if cieplo else 0.7)
        stary = g.get("balans") or [1.0, 1.0, 1.0]
        probuj("balans", {"balans": [round(a * b, 4) for a, b in zip(stary, z)]}, lambda x: x["dominanta"],
               lambda a, b: b < a - 1.0)
    # 3. kontrast wokół szarości 18%: tylko płaski obraz, noc bez rozciągania
    lo, hi = PROGI["kontrast"]
    if not noc and m["kontrast"] < lo:
        k = min(1 + KONTRAST_MAX, 0.55 / max(m["kontrast"], 0.1))
        probuj("kontrast", _kontrast(g, k), lambda x: _odleglosc(x["kontrast"], lo, hi), lambda a, b: b < a - 0.005)
    # 4. gęstość: wyblakły obraz w górę (HSV 1,10), nasycony kolec w dół
    lo, hi = PROGI["nasycenie"]
    if m["nasycenie"] < lo and not noc:
        probuj("gestosc", {"gestosc": 10}, lambda x: _odleglosc(x["nasycenie"], lo, hi), lambda a, b: b < a - 0.3)
    elif m["nasycenie_p95"] > PROGI["kolec"]:
        probuj("gestosc", {"gestosc": -10}, lambda x: x["nasycenie_p95"], lambda a, b: b < a - 1)
    return {"grade": g, "przed": m0, "po": m, "kroki": kroki}


# ------------------------------------------------------------------ dopasowanie ujęć

def dopasuj(wzor: dict, frames: list, twarze: list | None, baza: dict | None = None, sila: float = 0.7) -> dict:
    """Ujęcie do ujęcia wzorcowego (pomiar `wzor`): ekspozycja (skóra albo mediana), balans (Lab a, b), kontrast
    (p90 − p10), gęstość (chroma); każda zmiana ograniczona i ze `sila` 0…1, każda zostaje tylko, gdy zbliża
    liczbę do wzorca."""
    g = dict(baza or {})
    m0 = pomiar(_po(frames, ed.kolor_norm(g)), twarze)
    m, kroki = m0, []

    def probuj(nazwa, zmiana, liczba):
        nonlocal g, m
        nowy = ed.kolor_norm({**g, **zmiana}) or {}
        mn = pomiar(_po(frames, nowy), twarze)
        ok = liczba(mn) < liczba(m) - 1e-3 and mn["przepalenia"] <= m["przepalenia"] + 1.0
        kroki.append({"krok": nazwa, "zmiana": zmiana, "przed": round(liczba(m), 3), "po": round(liczba(mn), 3),
                      "decyzja": "zostaje" if ok else "wraca"})
        if ok:
            g, m = nowy, mn

    sk = wzor.get("skora") and m.get("skora")
    ref = (lambda x: (x.get("skora") or {}).get("jasnosc", x["jasnosc"])) if sk else (lambda x: x["jasnosc"])
    if ref(m) > 0.01 and ref(wzor) > 0.01:
        ev = max(-EV_MAX, min(EV_MAX, sila * 2.4 * math.log2(ref(wzor) / ref(m))))
        if abs(ev) >= 0.05:
            probuj("ekspozycja", {"ekspozycja": round((g.get("ekspozycja") or 0) + ev, 2)}, lambda x: abs(ref(x) - ref(wzor)))
    da, db = wzor["a"] - m["a"], wzor["b"] - m["b"]
    if math.hypot(da, db) > 1.5:
        # Lab b w górę = cieplej (R w górę, B w dół), a w górę = magenta (G w dół); ok. 1 jednostka na 1% zysku
        z = [1 + sila * (0.006 * db + 0.003 * da), 1 - sila * 0.006 * da, 1 - sila * (0.009 * db)]
        z = [min(1 + ZYSK_MAX, max(1 - ZYSK_MAX, v)) for v in z]
        stary = g.get("balans") or [1.0, 1.0, 1.0]
        probuj("balans", {"balans": [round(a * b, 4) for a, b in zip(stary, z)]},
               lambda x: math.hypot(wzor["a"] - x["a"], wzor["b"] - x["b"]))
    if m["kontrast"] > 0.05 and abs(wzor["kontrast"] - m["kontrast"]) > 0.03:
        k = max(1 - KONTRAST_MAX, min(1 + KONTRAST_MAX, (wzor["kontrast"] / m["kontrast"]) ** sila))
        probuj("kontrast", _kontrast(g, k), lambda x: abs(wzor["kontrast"] - x["kontrast"]))
    if m["nasycenie"] > 1 and abs(wzor["nasycenie"] - m["nasycenie"]) > 1.5:
        d = max(-20, min(20, round(sila * (wzor["nasycenie"] / m["nasycenie"] - 1) * 100)))
        if d:
            probuj("gestosc", {"gestosc": int((g.get("gestosc") or 0) + d)}, lambda x: abs(wzor["nasycenie"] - x["nasycenie"]))
    return {"grade": g, "wzor": wzor, "przed": m0, "po": m, "kroki": kroki}


# ------------------------------------------------------------------ looki

def looki() -> list[dict]:
    """Biblioteka: przepisy looki/*.json (nazwa, do czego, siła i wykończenie, na które look jest zaprojektowany)."""
    out = []
    for p in sorted(LOOKI.glob("*.json")):
        d = json.loads(p.read_text(encoding="utf-8"))
        out.append({"nazwa": p.stem, "do_czego": d.get("do_czego", ""), **ed.kolor_look_domyslne(p.stem), "plik": p.as_posix()})
    return out


def wypiecz_looki(katalog: Path = LOOKI) -> list[Path]:
    """Każdy przepis <nazwa>.json → <nazwa>.cube (33 punkty, pełna siła): do innych programów i do podglądu."""
    out = []
    for p in sorted(katalog.glob("*.json")):
        d = json.loads(p.read_text(encoding="utf-8"))
        g = {k: v for k, v in (d.get("grade") or {}).items() if k not in ("look", "wykonczenie")}
        n = ed.KOLOR_LUT_N
        s = [i / (n - 1) for i in range(n)]
        lut = ed.kolor_lut(g) or [(r, gg, b) for b in s for gg in s for r in s]
        cube = p.with_suffix(".cube")
        cube.write_text(ed.kolor_cube_tekst(lut, n, p.stem), encoding="utf-8")
        out.append(cube)
    return out


def _wzor_stat(frames) -> dict:
    """Statystyki wzorca do nauki looku: jasność w percentylach i barwa (Lab a, b) cieni, środka i świateł."""
    px = np.concatenate([f.reshape(-1, 3) for f in frames])
    y = _y(px)
    lab = _lab(px)
    out = {"q": [float(np.percentile(y, q)) for q in (1, 10, 25, 50, 75, 90, 99)]}
    chroma = np.hypot(lab[:, 1], lab[:, 2])
    for nazwa, (lo, hi) in (("cienie", (0.0, 0.3)), ("srodek", (0.3, 0.7)), ("swiatla", (0.7, 1.01))):
        m = (y >= lo) & (y < hi)            # barwa pasma z jego 30% najmniej nasyconych pikseli (czerwona koszula
        if m.sum() > 50:                    # w cieniach to przedmiot, nie barwa cieni)
            m &= chroma <= np.percentile(chroma[m], 30)
        out[nazwa] = [float(lab[m, 1].mean()), float(lab[m, 2].mean())] if m.sum() > 15 else [0.0, 0.0]
    out["chroma"] = float(np.hypot(lab[:, 1], lab[:, 2]).mean())
    return out


def _lab_na_rgb(L: float, a: float, b: float) -> list[float]:
    """Lab → sRGB 0…1 (do przeliczenia odcienia pasma na przesunięcie kanałów)."""
    fy = (L + 16) / 116
    fx, fz = fy + a / 500, fy - b / 200
    xyz = [(t ** 3 if t ** 3 > 0.008856 else (t - 16 / 116) / 7.787) * w for t, w in zip((fx, fy, fz), (0.95047, 1.0, 1.08883))]
    m = [[3.2406, -1.5372, -0.4986], [-0.9689, 1.8758, 0.0415], [0.0557, -0.2040, 1.0570]]
    lin = [sum(m[i][j] * xyz[j] for j in range(3)) for i in range(3)]
    return [max(0.0, 1.055 * v ** (1 / 2.4) - 0.055 if v > 0.0031308 else 12.92 * v) for v in lin]


def naucz_przepis(wzor: list, zrodlo: list | None) -> dict:
    """Look ze statystyk wzorca (przepis grade'u, czytelny i do poprawienia): barwa cieni (CDL offset) i świateł
    (CDL slope) z Lab a, b pasm, gęstość z chroma; ze źródłem także krzywa jasności z percentyli (źródło → wzorzec),
    bez źródła tylko uniesiona czerń i zbita biel wzorca."""
    w = _wzor_stat(wzor)
    z = _wzor_stat(zrodlo) if zrodlo else None
    g: dict = {}
    for pasmo, L, klucz in (("cienie", 20.0, "cienie"), ("swiatla", 80.0, "swiatla")):
        da = w[pasmo][0] - (z[pasmo][0] if z else 0.0)
        db = w[pasmo][1] - (z[pasmo][1] if z else 0.0)
        cel, zero = _lab_na_rgb(L, da, db), _lab_na_rgb(L, 0, 0)
        if klucz == "cienie":
            g["cienie"] = [round(max(-0.03, min(0.03, c - n)), 4) for c, n in zip(cel, zero)]
        else:
            g["swiatla"] = [round(max(0.92, min(1.08, c / max(n, 1e-3))), 4) for c, n in zip(cel, zero)]
    if z:
        xs, ys = z["q"], w["q"]
        pts = [[0.0, min(0.08, max(0.0, ys[0] - xs[0]))]] + [[round(x, 4), round(x + max(-0.15, min(0.15, y - x)), 4)]
                                                           for x, y in zip(xs[1:-1], ys[1:-1]) if 0.03 < x < 0.97]
        pts.append([1.0, round(max(0.85, min(1.0, 1 - (xs[-1] - ys[-1]))), 4)])
        g["krzywe"] = {"master": pts}
        ratio = w["chroma"] / max(z["chroma"], 1)
    else:
        czern, biel = w["q"][0], w["q"][-1]
        g["krzywe"] = {"master": [[0.0, round(min(0.12, max(0.0, czern)), 4)], [0.5, 0.5], [1.0, round(max(0.85, min(1.0, biel)), 4)]]}
        ratio = w["chroma"] / 22.0
    g["gestosc"] = int(max(-30, min(30, round((ratio - 1) * 60))))
    g["skora"] = 0.6
    return ed.kolor_norm(g) or {}


def naucz_tablice(zrodlo: list, wzor: list, n: int = 17):
    """Para surowe/gotowe (te same klatki przed i po gradzie): tablica 3D z uśrednienia par pikseli w komórkach
    n³; puste i rzadkie komórki biorą wartość z dopasowania globalnego (wielomian 2. stopnia na kanał)."""
    x = np.concatenate([f.reshape(-1, 3) for f in zrodlo]).astype(np.float64)
    y = np.concatenate([f.reshape(-1, 3) for f in wzor]).astype(np.float64)

    def cechy(v):
        r, g, b = v[:, 0], v[:, 1], v[:, 2]
        return np.stack([r, g, b, r * r, g * g, b * b, r * g, r * b, g * b, np.ones_like(r)], 1)
    wsp, *_ = np.linalg.lstsq(cechy(x), y, rcond=None)
    idx = np.clip(np.rint(x * (n - 1)).astype(np.int64), 0, n - 1)
    k = idx[:, 0] + n * idx[:, 1] + n * n * idx[:, 2]
    cnt = np.bincount(k, minlength=n ** 3).astype(np.float64)
    suma = np.stack([np.bincount(k, y[:, c], minlength=n ** 3) for c in range(3)], 1)
    s = np.linspace(0, 1, n)
    bb, gg, rr = np.meshgrid(s, s, s, indexing="ij")
    siatka = np.stack([rr.ravel(), gg.ravel(), bb.ravel()], 1)
    baza = cechy(siatka) @ wsp
    w = (cnt / (cnt + 20))[:, None]
    srednia = suma / np.maximum(cnt, 1)[:, None]
    tab = np.clip(w * srednia + (1 - w) * baza, 0, 1).reshape(n, n, n, 3)
    m = ed.KOLOR_LUT_N                                     # do 33 punktów, tą samą interpolacją co render
    s33 = np.linspace(0, 1, m)
    b3, g3, r3 = np.meshgrid(s33, s33, s33, indexing="ij")
    duza = zastosuj(tab.astype(np.float32), np.stack([r3, g3, b3], -1).reshape(-1, 1, 3).astype(np.float32))
    return [tuple(float(v) for v in p) for p in duza.reshape(-1, 3)]


# ------------------------------------------------------------------ arkusz i scopes

def _opis(m: dict) -> str:
    s = (f"jasność {m['jasnosc']:.2f} (p10 {m['p10']:.2f}, p90 {m['p90']:.2f})  przepalenia {m['przepalenia']:.1f}%  "
         f"czernie {m['czernie']:.1f}%  dominanta {m['dominanta']:.1f}  nasycenie {m['nasycenie']:.0f}")
    if m.get("skora"):
        s += f"  skóra {m['skora']['odcien']:.0f}° {m['skora']['jasnosc']:.2f}"
    return s


def arkusz(wiersze: list[dict], out: Path, tytul: str = "") -> Path:
    """JPG: wiersz = klatka przed | po (każda 640 px szerokości) i pod nimi liczby pomiaru przed i po.
    `wiersze`: {"src", "t", "grade", "przed", "po", "podpis"}."""
    from PIL import Image, ImageDraw  # noqa: PLC0415
    font, maly = wl.czcionka(22, gruby=True), wl.czcionka(16)
    W = 640
    obrazy = []
    for r in wiersze:
        v = wl.probe(r["src"])["video"]
        w = W
        h = wl.even(W * v["height"] / v["width"])
        pary = []
        for g in (None, r["grade"]):
            raw = klatka_rgb(r["src"], r["t"], w, h, g)
            a = np.frombuffer(raw, np.uint16).reshape(h, w, 3) >> 8
            pary.append(Image.fromarray(a.astype(np.uint8)))
        obrazy.append((r, pary, h))
    gora = 44 if tytul else 0
    H = gora + sum(h + 64 for _, _, h in obrazy)
    ark = Image.new("RGB", (2 * W + 12, H), (24, 24, 24))
    d = ImageDraw.Draw(ark)
    if tytul:
        d.text((12, 10), tytul, font=font, fill=(240, 240, 240))
    y = gora
    for r, (a, b), h in obrazy:
        ark.paste(a, (0, y))
        ark.paste(b, (W + 12, y))
        d.text((8, y + 6), "przed", font=maly, fill=(255, 255, 255), stroke_width=2, stroke_fill=(0, 0, 0))
        d.text((W + 20, y + 6), "po " + r.get("podpis", ""), font=maly, fill=(255, 255, 255), stroke_width=2,
               stroke_fill=(0, 0, 0))
        d.text((8, y + h + 6), "przed: " + _opis(r["przed"]), font=maly, fill=(200, 200, 200))
        d.text((8, y + h + 32), "po:    " + _opis(r["po"]), font=maly, fill=(255, 230, 150))
        y += h + 64
    out.parent.mkdir(parents=True, exist_ok=True)
    ark.save(out, quality=90)
    return out


def scopes(src: Path, t: float, grade: dict | None, out: Path) -> Path:
    """PNG 1280×720: klatka, waveform, parade RGB, wektoroskop (z linią skóry 123°, gdy jest Pillow)."""
    v = wl.probe(src)["video"] or {}
    out.parent.mkdir(parents=True, exist_ok=True)
    r = subprocess.run([ffmpeg(), "-nostdin", "-hide_banner", "-loglevel", "error", "-y", *FF_LIMIT, "-ss", f"{t:.3f}",
                        "-i", str(src), "-frames:v", "1", "-filter_complex", ed.kolor_scopes_vf(grade, v.get("sdr") or ""),
                        str(out)], capture_output=True, text=True)
    if r.returncode:
        raise SystemExit(f"scopes: ffmpeg {r.stderr[-400:]}")
    try:
        from PIL import Image, ImageDraw  # noqa: PLC0415
    except ImportError:
        return out
    im = Image.open(out).convert("RGB")
    d = ImageDraw.Draw(im)
    cx, cy, rr = 640 + 140 + 180, 360 + 180, 170          # środek wektoroskopu (oś Cb w prawo, Cr w górę)
    a = math.radians(SKORA_LINIA)
    d.line([(cx, cy), (cx + rr * math.cos(a), cy - rr * math.sin(a))], fill=(255, 200, 150), width=1)
    im.save(out)
    return out


# ------------------------------------------------------------------ nałożenie

def naloz(src: Path, grade: dict, out: Path, od: float | None = None, do: float | None = None) -> dict:
    """Grade → plik: ten sam łańcuch co eksport edytora, koder koder_wideo z przepływnością dla platform."""
    info = wl.probe(src)
    v = info["video"]
    kod = ed.koder_wideo(18, "medium", wymiar=(v["width"], v["height"]))
    vf = kod.obraz(",".join(x for x in (ed.kolor_lancuch(grade, v.get("sdr") or "", min(v["width"], v["height"])),
                                       "setsar=1", "format=yuv420p") if x))
    cmd = [ffmpeg(), "-nostdin", "-hide_banner", "-loglevel", "error", "-y", *FF_LIMIT, *kod.wejscie]
    if od:
        cmd += ["-ss", f"{od:.3f}"]
    cmd += ["-i", str(src)]
    if do:
        cmd += ["-t", f"{do - (od or 0):.3f}"]
    cmd += ["-filter_complex", f"[0:v]{vf}[v]", "-map", "[v]", "-map", "0:a?", *kod.wyjscie, "-c:a", "aac", "-b:a", "192k",
            "-movflags", "+faststart", str(out)]
    t0 = time.time()
    r = subprocess.run(cmd, capture_output=True, text=True)
    if r.returncode:
        raise SystemExit(f"naloz: ffmpeg {r.stderr[-500:]}")
    return {"plik": out.as_posix(), "sek": round(time.time() - t0, 2), "koder": kod.rodzaj}


# ------------------------------------------------------------------ polecenia

def _drukuj(d) -> None:
    print(json.dumps(d, ensure_ascii=False, indent=1))


def _zapisz(d: dict, o: str | None) -> None:
    if o:
        Path(o).parent.mkdir(parents=True, exist_ok=True)
        Path(o).write_text(json.dumps(d, ensure_ascii=False, indent=1), encoding="utf-8")


def _klatki_i_twarze(src: Path, od, do, n, grade=None, z_twarzami=True):
    """(chwile, klatki, twarze, uwaga o skórze) dla pomiaru pliku."""
    ts = chwile(src, od, do, n)
    fr = klatki(src, ts, grade=grade)
    tw, uwaga = twarze_z_uwaga(fr) if z_twarzami else (None, None)
    return ts, fr, tw, uwaga


def _pomiar_pliku(src: Path, od, do, n, grade=None, z_twarzami=True):
    ts, fr, tw, uwaga = _klatki_i_twarze(src, od, do, n, grade, z_twarzami)
    if uwaga:
        print(f"uwaga: {uwaga}", file=sys.stderr)
    return ts, fr, tw


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    sub = ap.add_subparsers(dest="cmd", required=True)

    def zakres(p):
        p.add_argument("--od", type=float)
        p.add_argument("--do", type=float)
        p.add_argument("--klatek", type=int, default=KLATEK)
        p.add_argument("--bez-twarzy", action="store_true", help="bez wykrywania twarzy (bez liczb skóry)")

    p = sub.add_parser("pomiar")
    p.add_argument("plik")
    p.add_argument("--grade")
    zakres(p)
    p = sub.add_parser("auto")
    p.add_argument("plik")
    p.add_argument("--grade", help="grade bazowy (np. z looku): auto dopisuje do niego")
    p.add_argument("-o", "--wyjscie")
    zakres(p)
    p = sub.add_parser("dopasuj")
    p.add_argument("wzor")
    p.add_argument("ujecia", nargs="+")
    p.add_argument("--sila", type=float, default=0.7)
    p.add_argument("-o", "--wyjscie", help="katalog na <ujęcie>.kolor.json")
    zakres(p)
    p = sub.add_parser("look")
    p.add_argument("nazwa", help="lista | wypiecz | nazwa looku albo ścieżka .json/.cube")
    p.add_argument("--sila", type=float, help="domyślnie siła z przepisu looku")
    p.add_argument("--grade")
    p.add_argument("-o", "--wyjscie")
    p = sub.add_parser("naucz")
    p.add_argument("wzorzec")
    p.add_argument("--nazwa", required=True)
    p.add_argument("--zrodlo", help="surowy materiał (z --para: te same klatki przed gradem)")
    p.add_argument("--para", action="store_true", help="wzorzec i źródło to ta sama scena po i przed gradem")
    p.add_argument("-o", "--wyjscie", help="katalog looku (domyślnie pamięć Wideografa: looki)")
    zakres(p)
    p = sub.add_parser("naloz")
    p.add_argument("plik")
    p.add_argument("--grade", required=True)
    p.add_argument("-o", "--wyjscie", required=True)
    p.add_argument("--od", type=float)
    p.add_argument("--do", type=float)
    p = sub.add_parser("arkusz")
    p.add_argument("pliki", nargs="+", help="plik albo plik@sekunda (klatka z tej chwili)")
    p.add_argument("--grade")
    p.add_argument("--auto", action="store_true")
    p.add_argument("--look")
    p.add_argument("--sila", type=float, help="domyślnie siła z przepisu looku")
    p.add_argument("--chwila", type=float, help="chwila klatki (domyślnie środek pliku)")
    p.add_argument("--tytul", default="")
    p.add_argument("-o", "--wyjscie", required=True)
    p.add_argument("--bez-twarzy", action="store_true")
    p = sub.add_parser("scopes")
    p.add_argument("plik")
    p.add_argument("--chwila", type=float, default=0.0)
    p.add_argument("--grade")
    p.add_argument("-o", "--wyjscie", required=True)
    p = sub.add_parser("lut")
    p.add_argument("--grade", required=True)
    p.add_argument("-o", "--wyjscie", required=True)
    a = ap.parse_args(argv)

    if a.cmd == "pomiar":
        src = Path(a.plik)
        ts, fr, tw, uw = _klatki_i_twarze(src, a.od, a.do, a.klatek, wczytaj_grade(a.grade), not a.bez_twarzy)
        _drukuj({"plik": src.as_posix(), "chwile": ts, **pomiar(fr, tw), **({"skora_uwaga": uw} if uw else {})})
    elif a.cmd == "auto":
        src = Path(a.plik)
        ts, fr, tw, uw = _klatki_i_twarze(src, a.od, a.do, a.klatek, None, not a.bez_twarzy)
        wynik = {"plik": src.as_posix(), **auto(fr, tw, wczytaj_grade(a.grade)), **({"skora_uwaga": uw} if uw else {})}
        _zapisz(wynik, a.wyjscie)
        _drukuj(wynik)
    elif a.cmd == "dopasuj":
        _, fw, tw = _pomiar_pliku(Path(a.wzor), a.od, a.do, a.klatek, None, not a.bez_twarzy)
        wzor = pomiar(fw, tw)
        wyniki = []
        for u in a.ujecia:
            src = Path(u)
            _, fr, tu = _pomiar_pliku(src, None, None, a.klatek, None, not a.bez_twarzy)
            w = {"plik": src.as_posix(), **dopasuj(wzor, fr, tu, None, a.sila)}
            if a.wyjscie:
                _zapisz(w, str(Path(a.wyjscie) / f"{src.stem}.kolor.json"))
            wyniki.append(w)
        _drukuj(wyniki)
    elif a.cmd == "look":
        if a.nazwa == "lista":
            _drukuj(looki())
        elif a.nazwa == "wypiecz":
            _drukuj([p.as_posix() for p in wypiecz_looki()])
        else:
            if ed.kolor_look_plik(a.nazwa) is None:
                raise SystemExit(f"nie ma looku {a.nazwa!r}: kolor.py look lista")
            g = ed.kolor_z_lookiem(wczytaj_grade(a.grade), a.nazwa, a.sila)
            _zapisz(g, a.wyjscie)
            _drukuj(g)
    elif a.cmd == "naucz":
        _, fw, _ = _pomiar_pliku(Path(a.wzorzec), a.od, a.do, a.klatek, None, False)
        kat = Path(a.wyjscie) if a.wyjscie else wl.cache_dir("looki")
        kat.mkdir(parents=True, exist_ok=True)
        if a.para:
            if not a.zrodlo:
                raise SystemExit("--para wymaga --zrodlo (te same klatki przed gradem)")
            _, fz, _ = _pomiar_pliku(Path(a.zrodlo), a.od, a.do, a.klatek, None, False)
            lut = naucz_tablice(fz, fw)
            cube = kat / f"{a.nazwa}.cube"
            cube.write_text(ed.kolor_cube_tekst(lut, ed.KOLOR_LUT_N, a.nazwa), encoding="utf-8")
            _drukuj({"look": cube.as_posix(), "rodzaj": "LUT z pary", "grade": {"look": {"nazwa": cube.as_posix(), "sila": 1.0}}})
        else:
            fz = _pomiar_pliku(Path(a.zrodlo), None, None, a.klatek, None, False)[1] if a.zrodlo else None
            g = naucz_przepis(fw, fz)
            plik = kat / f"{a.nazwa}.json"
            plik.write_text(json.dumps({"do_czego": f"nauczony z {Path(a.wzorzec).name}", "grade": g}, ensure_ascii=False, indent=1),
                            encoding="utf-8")
            wypiecz = wypiecz_looki(kat)
            _drukuj({"look": plik.as_posix(), "cube": [p.as_posix() for p in wypiecz if p.stem == a.nazwa],
                     "rodzaj": "przepis ze statystyk", "grade": g})
    elif a.cmd == "naloz":
        _drukuj(naloz(Path(a.plik), wczytaj_grade(a.grade), Path(a.wyjscie), a.od, a.do))
    elif a.cmd == "arkusz":
        wiersze = []
        for f in a.pliki:
            nazwa, _, sek = f.rpartition("@")
            src = Path(nazwa) if nazwa and sek.replace(".", "", 1).isdigit() else Path(f)
            dur = wl.probe(src)["duration"] or 0.0
            t = float(sek) if src != Path(f) else a.chwila if a.chwila is not None else dur / 2
            fr0 = klatki(src, [t])
            tw, uw = (None, None) if a.bez_twarzy else twarze_z_uwaga(fr0)
            g, podpis = wczytaj_grade(a.grade), "grade"
            if a.auto:                       # fundament przed lookiem: auto na grade bazowym
                g, podpis = auto(fr0, tw, g)["grade"], "auto"
            if a.look:
                g = ed.kolor_z_lookiem(g, a.look, a.sila)
                podpis = f"{podpis} + {Path(a.look).stem} {(g.get('look') or {}).get('sila', 0):g}"
            wiersze.append({"src": src, "t": t, "grade": g, "podpis": podpis, "przed": pomiar(fr0, tw),
                            "po": pomiar(klatki(src, [t], grade=g), tw), "skora_uwaga": uw})
        out = arkusz(wiersze, Path(a.wyjscie), a.tytul)
        _drukuj([{"plik": w["src"].as_posix(), "grade": w["grade"], "przed": w["przed"], "po": w["po"],
                  **({"skora_uwaga": w["skora_uwaga"]} if w["skora_uwaga"] else {})} for w in wiersze])
        print(f"MEDIA:{out}")
    elif a.cmd == "scopes":
        out = scopes(Path(a.plik), a.chwila, wczytaj_grade(a.grade), Path(a.wyjscie))
        print(f"MEDIA:{out}")
    elif a.cmd == "lut":
        g, out = wczytaj_grade(a.grade), Path(a.wyjscie)
        out.parent.mkdir(parents=True, exist_ok=True)
        if out.suffix.lower() == ".png":
            out.write_bytes(ed.kolor_lut_png(g))
        else:
            n = ed.KOLOR_LUT_N
            s = [i / (n - 1) for i in range(n)]
            out.write_text(ed.kolor_cube_tekst(ed.kolor_lut(g) or [(r, gg, b) for b in s for gg in s for r in s], n, out.stem),
                           encoding="utf-8")
        print(out.as_posix())
    return 0


if __name__ == "__main__":
    sys.exit(main())
