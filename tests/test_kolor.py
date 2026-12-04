"""Tor koloru: grade → jedna tablica 3D (edytor.kolor_lut) w eksporcie edytora, w kolor.py i w podglądzie; pomiar,
auto z zasadą „zmiana bez lepszej liczby wraca”, dopasowanie ujęć, nauka looku, biblioteka looków, koder."""

from __future__ import annotations

import json
import math
import shutil
import struct
import subprocess
import sys
import zlib
from pathlib import Path

import pytest

from conftest import REPO, load_script

ed = load_script("hq/plugin/edytor.py", "jarvo_edytor_kolor_tor_test")
sys.path.insert(0, str(REPO / "profiles" / "jarvo-wideo" / "scripts"))
import kolor  # noqa: E402

HAS_FF = bool(shutil.which("ffmpeg") and shutil.which("ffprobe"))
LIMIT = ["-threads", "2", "-filter_threads", "2", "-filter_complex_threads", "2"]
PROBKI = [(0, 0, 0), (65535, 65535, 65535), (32768, 32768, 32768), (52000, 38000, 30000), (12000, 30000, 52000),
          (30000, 45000, 15000), (60000, 8000, 9000), (4000, 4000, 6000), (47000, 47000, 44000), (20000, 13000, 9000)]
GRADE = {"ekspozycja": 0.4, "balans": [1.05, 1.0, 0.93], "contrast": 15, "swiatla": [1.03, 1.0, 0.97],
         "cienie": [0.0, 0.01, 0.02], "krzywe": {"master": [[0, 0.04], [0.5, 0.5], [1, 0.96]]},
         "odcienie": {"zielen": -30}, "gestosc": 10, "vibrance": 10, "look": {"nazwa": "teal-pomarancz", "sila": 0.35}}


def _lut3d(tmp_path: Path, vf: str, probki=PROBKI) -> list[tuple[float, float, float]]:
    """Piksele RGB 16 bit przez łańcuch ffmpeg (bez YUV: rgb48 → gbrp16le → rgb48)."""
    raw = tmp_path / "in.rgb48"
    raw.write_bytes(b"".join(struct.pack("<3H", *p) for p in probki))
    out = subprocess.run(["ffmpeg", "-loglevel", "error", *LIMIT, "-f", "rawvideo", "-pix_fmt", "rgb48le", "-s",
                          f"{len(probki)}x1", "-i", str(raw), "-vf", f"{vf},format=rgb48le", "-f", "rawvideo", "-"],
                         capture_output=True, check=True).stdout
    v = struct.unpack(f"<{3 * len(probki)}H", out)
    return [tuple(x / 65535 for x in v[3 * i:3 * i + 3]) for i in range(len(probki))]


def test_neutralny_grade_nic_nie_zmienia():
    for g in (None, {}, {"skora": 0.3}, {"pivot": 0.4}, {"look": {"nazwa": "cieply-film", "sila": 0}},
              {"balans": [1, 1, 1], "krzywe": {"master": [[0, 0], [1, 1]]}}):
        assert ed.kolor_lut(g) is None and ed.kolor_filter(g) == "" and ed.kolor_lancuch(g, "", 720) == ""


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_tablica_tozsamosci_w_granicy_1_255(tmp_path):
    n = ed.KOLOR_LUT_N
    s = [i / (n - 1) for i in range(n)]
    cube = tmp_path / "id.cube"
    cube.write_text(ed.kolor_cube_tekst([(r, g, b) for b in s for g in s for r in s], n), encoding="utf-8")
    wyn = _lut3d(tmp_path, f"format=gbrp16le,lut3d=file={ed._sciezka_filtra(cube)}:interp=tetrahedral")
    for p, w in zip(PROBKI, wyn):
        assert max(abs(a / 65535 - b) for a, b in zip(p, w)) <= 1 / 255, p


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_ffmpeg_liczy_jak_przepis(tmp_path):
    """Tablica .cube w lut3d (kolejność, interpolacja tetrahedralna) daje to samo co funkcja grade'u w punkcie."""
    f = ed._kolor_punkt(ed.kolor_norm(GRADE))
    wyn = _lut3d(tmp_path, ed.kolor_filter(GRADE))
    for p, w in zip(PROBKI, wyn):
        oczekiwane = f(*(x / 65535 for x in p))
        assert max(abs(a - b) for a, b in zip(oczekiwane, w)) <= 1.5 / 255, (p, oczekiwane, w)


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_edytor_i_kolor_py_daja_to_samo(tmp_path):
    """Ten sam grade przez eksport edytora (build_command) i przez kolor.py (klatka, naloz): ten sam łańcuch filtrów
    i ten sam obraz."""
    src = tmp_path / "a.mp4"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", *LIMIT, "-f", "lavfi", "-i", "testsrc2=s=320x240:r=25:d=2",
                    "-pix_fmt", "yuv420p", str(src)], check=True)
    p = ed.normalize({"canvas": {"w": 320, "h": 240, "fps": 25}, "clips": [{"src": str(src), "in": 0, "out": 2, "color": GRADE}]},
                     lambda s: Path(s) if Path(s).is_file() else None)
    graf = ed.build_command(p, {str(src): False}, [], tmp_path / "o.mp4")
    graf = graf[graf.index("-filter_complex") + 1]
    assert ed.kolor_lancuch(GRADE, "", 240, "k0") in graf
    w, h = 320, 240
    z_kolor = kolor.klatka_rgb(src, 1.0, w, h, ed.kolor_norm(GRADE))
    z_edytora = subprocess.run(["ffmpeg", "-loglevel", "error", *LIMIT, "-ss", "1.0", "-i", str(src), "-frames:v", "1",
                                "-vf", f"scale={w}:{h}:flags=area,{ed.kolor_filter(GRADE, 'k0', 240)},format=rgb48le",
                                "-f", "rawvideo", "-"], capture_output=True, check=True).stdout
    assert z_kolor == z_edytora


def test_norm_pola_i_zakresy():
    k = ed.kolor_norm({"ekspozycja": 9, "odcien": -150, "balans": [3, 1, 0.1], "cienie": [0.5, 0, 0], "pivot": 0.5,
                       "krzywe": {"master": [[1, 0.9], [0, 0.1], [0.5, "x"], "zle"], "r": [[0, 0], [1, 1]]},
                       "odcienie": {"zielen": -30.4, "nie-ma": 5}, "look": {"nazwa": " analog ", "sila": 3},
                       "wykonczenie": {"ziarno": 2, "winieta": 0, "ostrosc": -5}, "wejscie": "log", "contrast": 7})
    assert k == {"contrast": 7, "wejscie": "log", "ekspozycja": 3.0, "odcien": -100.0, "balans": [2.0, 1.0, 0.5],
                 "cienie": [0.2, 0.0, 0.0], "krzywe": {"master": [[0.0, 0.1], [0.5, 0.0], [1.0, 0.9]]},
                 "odcienie": {"zielen": -30}, "look": {"nazwa": "analog", "sila": 1.0},
                 "wykonczenie": {"ziarno": 1.0, "ostrosc": -1.0}}
    assert ed.kolor_norm({"look": {"nazwa": "analog"}})["look"]["sila"] == ed.KOLOR_LOOK_SILA
    assert ed.kolor_norm({"look": "cieply", "contrast": 10}) == {"look": "cieply", "contrast": 10}   # stary projekt bez zmian


def test_ekspozycja_balans_i_swiatla():
    f = ed._kolor_punkt(ed.kolor_norm({"ekspozycja": 1}))
    assert f(1, 1, 1) == pytest.approx((1, 1, 1))                          # biel zostaje bielą (miękkie ramię)
    assert f(0.5, 0.5, 0.5)[0] == pytest.approx(min(1, 0.5 * 2 ** (1 / 2.4)), abs=0.02)
    assert f(0.9, 0.9, 0.9)[0] < 1 and f(0.95, 0.95, 0.95)[0] > f(0.9, 0.9, 0.9)[0]   # ramię rośnie, bez ścięcia
    g = ed._kolor_punkt(ed.kolor_norm({"balans": [1.1, 1, 0.9]}))
    r, _, b = g(0.5, 0.5, 0.5)
    assert r > 0.5 > b                                                     # wzmocnienie kanałów, szarość cieplej
    c = ed._kolor_punkt(ed.kolor_norm({"contrast": 40, "pivot": 0.3}))
    assert c(0.3, 0.3, 0.3)[0] == pytest.approx(0.3, abs=0.005)            # kontrast obraca się wokół punktu
    d = ed._kolor_punkt(ed.kolor_norm({"gestosc": 10, "skora": 0}))           # barwa w paśmie skóry: bez ochrony
    o = d(0.8, 0.5, 0.3)
    assert o[0] == pytest.approx(0.8) and o[2] < 0.3                       # gęstość: V stałe, kolor gęstszy


def test_ochrona_skory():
    """Look, który przesuwa barwy, rusza skórę mniej niż resztę; skora=0 wyłącza ochronę."""
    skora, niebo = (0.78, 0.58, 0.47), (0.45, 0.62, 0.85)

    def kat(rgb):
        y = 0.2126 * rgb[0] + 0.7152 * rgb[1] + 0.0722 * rgb[2]
        return math.degrees(math.atan2(rgb[0] - y, rgb[2] - y))

    def przesuniecie(g, c):
        return abs(kat(ed._kolor_punkt(ed.kolor_norm(g))(*c)) - kat(c))
    g = {"krzywe": {"r": [[0, 0], [0.5, 0.42], [1, 1]], "b": [[0, 0], [0.5, 0.6], [1, 1]]}, "skora": 0.9}
    assert przesuniecie(g, skora) < 0.3 * przesuniecie({**g, "skora": 0}, skora)
    assert przesuniecie(g, niebo) == pytest.approx(przesuniecie({**g, "skora": 0}, niebo), abs=0.01)
    assert ed.skora_waga(*skora) > 0.8 and ed.skora_waga(*niebo) == 0


def test_ochrona_skory_nasycenie_i_jasnosc():
    """Kroki twórcze i look podbijają chromę skóry najwyżej o 15% i ściemniają ją najwyżej o 0,02 (pełny limit od
    skora 0,6); poza skórą bez limitu; na granicy pasma skóry bez skoku."""
    skora = (0.72, 0.52, 0.42)

    def yc(c):
        y = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
        return y, math.hypot(c[0] - y, c[2] - y)
    mocny = {"gestosc": 60, "vibrance": 40, "krzywe": {"master": [[0, 0], [0.5, 0.38], [1, 1]]}}
    y0, c0 = yc(skora)
    y1, c1 = yc(ed._kolor_punkt(ed.kolor_norm({**mocny, "skora": 0.65}))(*skora))
    assert c1 <= c0 * 1.15 + 1e-6 and y1 >= y0 - 0.02 - 1e-6
    y2, c2 = yc(ed._kolor_punkt(ed.kolor_norm({**mocny, "skora": 0}))(*skora))
    assert c2 > c0 * 1.3 and y2 < y0 - 0.05                                    # bez ochrony kroki robią swoje
    niebo = (0.45, 0.62, 0.85)
    f = ed._kolor_punkt(ed.kolor_norm({**mocny, "skora": 0.65}))
    assert yc(f(*niebo))[1] > yc(niebo)[1] * 1.3                                # poza skórą bez limitu
    # przejście przez brzeg pasma skóry (odcień HSV 18 ± 35°): sąsiednie barwy różnią się najwyżej o 3/255
    wyn = []
    for i in range(121):
        h = (-20 + 0.6 * i) % 360
        r, g, b = (0.6 * (1 - 0.4 * max(0.0, min(1.0, abs((h / 60 + k) % 6 - 3) - 1))) + 0.15 for k in (0, 4, 2))
        wyn.append(f(r, g, b))
    assert max(abs(a - b) for p, q in zip(wyn, wyn[1:]) for a, b in zip(p, q)) < 3 / 255


def test_biblioteka_lookow():
    """8 przepisów: każdy mówi, do czego jest, chroni skórę (poza czernią i bielą), a .cube obok to jego wypiek."""
    looki = kolor.looki()
    assert len(looki) == 8
    for lk in looki:
        rec = json.loads(Path(lk["plik"]).read_text(encoding="utf-8"))
        norm = ed.kolor_norm(rec["grade"])
        assert rec["do_czego"].count(".") == 1 and set(rec["grade"]) <= set(norm) | {"skora"}, lk["nazwa"]
        assert lk["nazwa"] == "czb-film" or norm.get("skora", ed.KOLOR_LICZBY["skora"][2]) >= 0.6
        n, lut = ed.kolor_cube_wczytaj(Path(lk["plik"]).with_suffix(".cube"))
        assert n == ed.KOLOR_LUT_N and ed.kolor_look_plik(lk["nazwa"]) == Path(lk["plik"])
        nowe = ed.kolor_lut(rec["grade"])
        assert max(abs(a - b) for p, q in zip(nowe[::97], lut[::97]) for a, b in zip(p, q)) < 1e-5, lk["nazwa"]
    pol = ed._kolor_punkt(ed.kolor_norm({"look": {"nazwa": "teal-pomarancz", "sila": 0.5}}))
    pelny = ed._kolor_punkt(ed.kolor_norm({"look": {"nazwa": "teal-pomarancz", "sila": 1.0}}))
    c = (0.2, 0.3, 0.35)
    assert pol(*c)[2] == pytest.approx((c[2] + pelny(*c)[2]) / 2, abs=1e-6)   # siła miesza wynik looku z wejściem


def test_look_niesie_swoja_sile_i_wykonczenie():
    """Przepis mówi, z jaką siłą i wykończeniem look jest zaprojektowany: bez podanej siły grade bierze je z przepisu,
    podana siła wygrywa, a wykończenie ustawione w grade zostaje."""
    dom = ed.kolor_look_domyslne("teal-pomarancz")
    rec = json.loads(ed.kolor_look_plik("teal-pomarancz").read_text(encoding="utf-8"))
    assert dom["sila"] == rec["sila"] and dom["wykonczenie"] == rec["wykonczenie"] and dom["wykonczenie"]
    g = ed.kolor_z_lookiem({"ekspozycja": 0.3}, "teal-pomarancz")
    assert g["look"] == {"nazwa": "teal-pomarancz", "sila": rec["sila"]} and g["wykonczenie"] == rec["wykonczenie"]
    assert g["ekspozycja"] == 0.3
    assert ed.kolor_z_lookiem(None, "teal-pomarancz", 0.2)["look"]["sila"] == 0.2
    wlasne = ed.kolor_z_lookiem({"wykonczenie": {"ziarno": 0.3}}, "teal-pomarancz")
    assert wlasne["wykonczenie"] == {"ziarno": 0.3}
    for lk in kolor.looki():
        assert 0.3 <= lk["sila"] <= 1 and lk["sila"] == ed.kolor_look_domyslne(lk["nazwa"])["sila"], lk["nazwa"]
    cube = ed.kolor_look_plik("teal-pomarancz").with_suffix(".cube")
    assert ed.kolor_look_domyslne(str(cube)) == {"sila": ed.KOLOR_LOOK_SILA, "wykonczenie": {}}


def test_look_z_tablicy_cube(tmp_path):
    n = 9
    s = [i / (n - 1) for i in range(n)]
    cube = tmp_path / "moj.cube"
    cube.write_text(ed.kolor_cube_tekst([(min(1, r * 1.1), g, b * 0.9) for b in s for g in s for r in s], n), encoding="utf-8")
    f = ed._kolor_punkt(ed.kolor_norm({"look": {"nazwa": str(cube), "sila": 1}, "skora": 0}))
    assert f(0.5, 0.4, 0.3) == pytest.approx((0.55, 0.4, 0.27), abs=1e-6)
    assert ed.kolor_look_plik("../x") is None and ed.kolor_look_plik("nie-ma-takiego") is None


def test_tablica_png_do_podgladu():
    png = ed.kolor_lut_png({"saturation": -100}, 5)
    assert png[:8] == b"\x89PNG\r\n\x1a\n" and struct.unpack(">II", png[16:24]) == (25, 5)
    raw = zlib.decompress(png[png.index(b"IDAT") + 4:png.index(b"IEND") - 8])
    wiersz = 1 + 25 * 3
    px = raw[1 * wiersz + 1 + 3 * (4 + 0 * 5): 1 * wiersz + 1 + 3 * (4 + 0 * 5) + 3]   # r = 4, g = 1, b = 0
    assert px[0] == px[1] == px[2]                                           # bez nasycenia: szarość
    ident = ed.kolor_lut_png(None, 3)
    raw = zlib.decompress(ident[ident.index(b"IDAT") + 4:ident.index(b"IEND") - 8])
    assert raw[1 + 3 * (2 + 3 * 1):1 + 3 * (2 + 3 * 1) + 3] == bytes([255, 0, 128])   # (r, g, b) = (1, 0, ½)


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_wykonczenie_dziala_w_ffmpeg(tmp_path):
    g = {"wykonczenie": {"poswiata": 0.2, "deband": 0.5, "winieta": 0.3, "ostrosc": 0.4, "ziarno": 0.3}, "contrast": 5}
    vf = ed.kolor_filter(g, "k", 240)
    assert vf.index("lut3d") < vf.index("cas=") < vf.index("[kw0]") < vf.index("blend=all_mode=screen") < vf.index("noise=")
    r = subprocess.run(["ffmpeg", "-loglevel", "error", *LIMIT, "-f", "lavfi", "-i", "testsrc2=s=320x240:r=25:d=0.2",
                        "-vf", vf + ",format=yuv420p", "-f", "null", "-"], capture_output=True, text=True)
    assert r.returncode == 0, r.stderr


def _rgb48(src: str, vf: str, w: int, h: int) -> list[int]:
    d = subprocess.run(["ffmpeg", "-loglevel", "error", *LIMIT, "-f", "lavfi", "-i", f"{src}:s={w}x{h}", "-frames:v", "1",
                        "-vf", f"format=gbrp16le,{vf},format=rgb48le", "-f", "rawvideo", "-"], capture_output=True, check=True).stdout
    return list(struct.unpack(f"<{w * h * 3}H", d))


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
@pytest.mark.parametrize("w,h", [(480, 270), (270, 480), (480, 480), (1920, 1080)])
def test_winieta_gladka_w_kazdym_kadrze(w, h):
    """Winieta: od środka do każdego rogu jasność maleje monotonicznie, bez skoku > 2/255; dolny róg przy sile 0,45
    traci 25% (najwięcej 26%), górny mniej (niebo); ten sam spadek przy każdym rozmiarze i proporcji."""
    for sila in (0.2, 0.45, 1.0):
        px = _rgb48("color=c=0x808080", ed.kolor_wykonczenie({"winieta": sila}, "k", min(w, h)), w, h)
        cx, cy = w // 2, int(h * ed.WINIETA_Y0)
        srodek = px[3 * (cy * w + cx) + 1]
        for rx, ry in ((0, 0), (w - 1, 0), (0, h - 1), (w - 1, h - 1)):
            prof = [px[3 * (round(cy + (ry - cy) * t / 300) * w + round(cx + (rx - cx) * t / 300)) + 1] / 257 for t in range(301)]
            assert all(b <= a + 1 / 257 for a, b in zip(prof, prof[1:])), (sila, rx, ry)   # jednostka 16 bit
            assert max(a - b for a, b in zip(prof, prof[1:])) <= 2.0, (sila, rx, ry)
        dol, gora = px[3 * ((h - 1) * w + w - 1) + 1] / srodek, px[3 * (w - 1) + 1] / srodek
        assert 1 - dol == pytest.approx(ed.WINIETA_ROG * sila, abs=0.015) and gora > dol


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_poswiata_na_pomniejszonej_kopii_jak_pelna(tmp_path):
    """Poświata liczona na kopii 4× mniejszej różni się od liczonej w pełnej rozdzielczości o mniej niż 2/255 w 99,9%
    pikseli wnętrza kadru (pas 2σ przy brzegu gblur liczy inaczej); na jednolitym polu daje dokładnie
    a + siła·g·(1 − a), także w ciemnych partiach, gdzie blend w 16 bitach z kryciem < 1 przelewał się w plamy barw."""
    w, h = 640, 360
    pelna = (f"split[a][b];[b]colorlevels=rimin=0.75:gimin=0.75:bimin=0.75,gblur=sigma={h / 16},"
             "colorchannelmixer=rr=0.3:gg=0.3:bb=0.3[c];[a][c]blend=all_mode=screen")
    a = _rgb48("testsrc2=r=1", pelna, w, h)
    b = _rgb48("testsrc2=r=1", ed.kolor_wykonczenie({"poswiata": 0.3}, "k", h), w, h)
    m = h // 8
    d = sorted(abs(a[i] - b[i]) / 257 for y in range(m, h - m) for x in range(m, w - m) for i in range(3 * (y * w + x), 3 * (y * w + x) + 3))
    assert d[int(len(d) * 0.999)] < 2.0 and sum(d) / len(d) < 0.1
    for kolor_tla, a0 in (("0x202020", 0x20 / 255), ("0xF0F0F0", 0xF0 / 255)):
        px = _rgb48(f"color=c={kolor_tla}", ed.kolor_wykonczenie({"poswiata": 0.45}, "k", 64), 64, 64)
        g = max(0.0, (a0 - 0.75) / 0.25)
        assert max(abs(v / 65535 - (a0 + 0.45 * g * (1 - a0))) for v in px) < 1 / 255, kolor_tla


def test_koder_przeplywnosc(monkeypatch):
    """Film dla platform: karta koduje z przepływnością (1080p 10 Mb/s, szczyt 12; 720p mniej), x264 crf ze szczytem;
    szkic i wywołania bez wymiaru zostają przy stałym qp."""
    assert ed.przeplywnosc(1080, 1920) == (10.0, 12.0) == ed.przeplywnosc(1920, 1080)
    assert ed.przeplywnosc(720, 1280) == (5.4, 6.5) and ed.przeplywnosc(64, 64) == (2.0, 2.0)
    monkeypatch.setenv("JARVO_WIDEO_KODER", "vaapi")
    monkeypatch.setattr(ed, "karty_vaapi", lambda: ["/dev/dri/renderD128"])
    w = ed.koder_wideo(20, "veryfast", wymiar=(1080, 1920)).wyjscie
    assert w[:9] == ["-c:v", "h264_vaapi", "-rc_mode", "VBR", "-b:v", "10M", "-maxrate", "12M", "-bufsize"]
    assert "CQP" in ed.koder_wideo(20, "veryfast").wyjscie and "CQP" in ed.koder_wideo(28, "ultrafast", wymiar=(1080, 1920)).wyjscie
    monkeypatch.setenv("JARVO_WIDEO_KODER", "cpu")
    w = ed.koder_wideo(20, "veryfast", limity=False, wymiar=(720, 1280)).wyjscie
    assert w == ["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p", "-maxrate", "6.5M", "-bufsize", "13M"]


# ------------------------------------------------------------------ numpy (Python narzędzi)

def _np():
    return pytest.importorskip("numpy")


def _scena(np, jasnosc=0.5, kontrast=1.0, cieplo=(1.0, 1.0, 1.0), h=60, w=80):
    """Sztuczna klatka: gradient, szare pole, plama koloru; parametry psują ją jak zły telefon."""
    y, x = np.mgrid[0:h, 0:w] / np.array([h - 1, w - 1])[:, None, None]
    img = np.stack([x * 0.6 + 0.2, x * 0.5 + 0.25 + 0.1 * y, y * 0.4 + 0.3], -1).astype(np.float32)
    img[10:30, 10:40] = 0.5
    img[35:55, 45:75] = (0.7, 0.35, 0.2)
    img = (img - 0.5) * kontrast + jasnosc
    return np.clip(img * np.array(cieplo, np.float32), 0, 1).astype(np.float32)


def test_pomiar_liczby():
    np = _np()
    m = kolor.pomiar([_scena(np)])
    assert 0.4 < m["jasnosc"] < 0.6 and m["p10"] < m["jasnosc"] < m["p90"] and m["kontrast"] == pytest.approx(m["p90"] - m["p10"], abs=0.002)
    assert m["przepalenia"] == 0 and m["czernie"] == 0 and m["skora"] is None and not m["noc"]
    zimna = kolor.pomiar([_scena(np, cieplo=(0.85, 1.0, 1.15))])
    assert zimna["dominanta"] > m["dominanta"] + 3 and zimna["b"] < m["b"]
    biel = np.ones((20, 20, 3), np.float32)
    assert kolor.pomiar([biel])["przepalenia"] == 100
    tw = [[[0.1, 0.1, 0.9, 0.9]]]
    skora = np.full((40, 40, 3), (0.78, 0.58, 0.47), np.float32)
    s = kolor.pomiar([skora], tw)["skora"]
    assert 115 < s["odcien"] < 135 and 0.6 < s["jasnosc"] < 0.7               # linia skóry ok. 123°


def test_tablica_numpy_jak_funkcja():
    np = _np()
    img = _scena(np)
    tab = kolor.tablica(ed.kolor_norm(GRADE))
    out = kolor.zastosuj(tab, img)
    f = ed._kolor_punkt(ed.kolor_norm(GRADE))
    for yy, xx in ((5, 5), (20, 20), (45, 60), (59, 79)):
        assert out[yy, xx] == pytest.approx(f(*img[yy, xx].tolist()), abs=1.5 / 255)


def test_auto_poprawia_albo_wraca():
    """Ciemna, płaska, zimna scena: auto rozjaśnia, ociepla i dodaje kontrastu, każda liczba lepsza; dobra scena
    zostaje bez zmian; scena nocna nie jest rozciągana."""
    np = _np()
    zla = kolor.auto([_scena(np, jasnosc=0.25, kontrast=0.5, cieplo=(0.85, 1.0, 1.15))])
    kroki = {k["krok"]: k for k in zla["kroki"]}
    assert {"ekspozycja", "balans", "swiatla", "cienie"} <= set(zla["grade"])      # kontrast to koła CDL wokół szarości 18%
    assert all(k["decyzja"] == "zostaje" for k in kroki.values() if k["krok"] != "gestosc")
    p, q = zla["przed"], zla["po"]
    assert q["jasnosc"] > p["jasnosc"] and q["dominanta"] < p["dominanta"] and q["kontrast"] > p["kontrast"]
    assert abs(zla["grade"]["ekspozycja"]) <= kolor.EV_MAX
    dobra = np.repeat(np.linspace(0.05, 0.95, 80, dtype=np.float32)[None, :, None], 60, 0).repeat(3, 2)
    dobra[20:40, 20:60] = (0.6, 0.45, 0.35)
    assert not {"ekspozycja", "balans", "swiatla"} & set(kolor.auto([dobra])["grade"])   # dobra scena: bez korekty
    noc = kolor.auto([_scena(np, jasnosc=0.1, kontrast=0.3)])
    assert noc["przed"]["noc"] and "swiatla" not in noc["grade"] and "balans" not in noc["grade"]


def test_auto_cofa_zmiane_bez_lepszej_liczby(monkeypatch):
    """Krok, po którym liczba nie jest lepsza, wraca (tu: pomiar po zmianie podstawiony gorszym)."""
    np = _np()
    prawdziwy = kolor.pomiar
    licznik = {"n": 0}

    def gorszy(frames, twarze=None):
        m = prawdziwy(frames, twarze)
        licznik["n"] += 1
        return m if licznik["n"] == 1 else {**m, "jasnosc": 0.05}
    monkeypatch.setattr(kolor, "pomiar", gorszy)
    w = kolor.auto([_scena(np, jasnosc=0.3)])
    assert w["kroki"][0]["krok"] == "ekspozycja" and w["kroki"][0]["decyzja"] == "wraca" and "ekspozycja" not in w["grade"]


def test_dopasuj_zbliza_do_wzorca():
    np = _np()
    wzor = kolor.pomiar([_scena(np)])
    w = kolor.dopasuj(wzor, [_scena(np, jasnosc=0.35, cieplo=(1.1, 1.0, 0.9))], None)
    p, q = w["przed"], w["po"]
    assert abs(q["jasnosc"] - wzor["jasnosc"]) < abs(p["jasnosc"] - wzor["jasnosc"])
    assert math.hypot(q["a"] - wzor["a"], q["b"] - wzor["b"]) < math.hypot(p["a"] - wzor["a"], p["b"] - wzor["b"])


def test_naucz_z_pary_i_ze_statystyk():
    np = _np()
    g = {"swiatla": [1.06, 1.0, 0.9], "cienie": [0.0, 0.01, 0.02], "contrast": 15}
    surowe = [_scena(np, jasnosc=j) for j in (0.35, 0.5, 0.65)]
    gotowe = [kolor.zastosuj(kolor.tablica(ed.kolor_norm(g)), f) for f in surowe]
    lut = kolor.naucz_tablice(surowe, gotowe)
    n = ed.KOLOR_LUT_N
    tab = np.asarray(lut, np.float32).reshape(n, n, n, 3)
    blad = np.abs(kolor.zastosuj(tab, surowe[1]) - gotowe[1]).mean()
    assert blad < 2 / 255
    przepis = kolor.naucz_przepis(gotowe, surowe)
    assert przepis["swiatla"][0] > przepis["swiatla"][2] and ed.kolor_norm(przepis) == przepis
    bez_zrodla = kolor.naucz_przepis([_scena(np, jasnosc=0.5, kontrast=0.8)], None)
    assert bez_zrodla["krzywe"]["master"][0][1] > 0                          # wzorzec z uniesioną czernią


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_kontrola_koloru_w_qa(tmp_path):
    """qa_wideo: ujęcie przepalone po zwykłym daje ostrzeżenia o przepaleniach i o skoku między ujęciami, z liczbami."""
    _np()
    qa = load_script("profiles/jarvo-wideo/scripts/qa_wideo.py", "jarvo_qa_kolor_test")
    f = tmp_path / "dwa.mp4"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", *LIMIT, "-f", "lavfi", "-i", "testsrc2=s=160x120:r=25:d=2",
                    "-f", "lavfi", "-i", "testsrc2=s=160x120:r=25:d=2", "-filter_complex",
                    "[1:v]eq=brightness=0.45:contrast=1.3[b];[0:v][b]concat=n=2:v=1[v]", "-map", "[v]", "-pix_fmt", "yuv420p",
                    str(f)], check=True)
    bledy, ostrz, m = qa.kontrola_koloru(f, 4.0)
    assert not bledy and m["ujecia"] == 2 and m["skoki"] == 1 and m["przepalenia"] > kolor.PROGI["przepalenia"]
    assert any(w.startswith("kolor: skok między sąsiednimi ujęciami (1×: 2.") for w in ostrz)
    assert any(w.startswith("kolor: przepalenia") for w in ostrz)
    _, ostrz, m = qa.kontrola_koloru(f, 4.0, [(2.0, 2.0)])                    # cięcie podane wprost
    assert m["ujecia"] == 2


@pytest.mark.skipif(not HAS_FF, reason="brak ffmpeg")
def test_bramka_mowi_o_skorze(tmp_path, monkeypatch):
    """Brak modelu twarzy: ostrzeżenie i skora_zmierzona false; model jest, twarzy brak: twarz false bez ostrzeżenia;
    kolor.py pomiar przy błędzie wykrywania podaje skora_uwaga w JSON."""
    _np()
    qa = load_script("profiles/jarvo-wideo/scripts/qa_wideo.py", "jarvo_qa_skora_test")
    f = tmp_path / "a.mp4"
    subprocess.run(["ffmpeg", "-loglevel", "error", "-y", *LIMIT, "-f", "lavfi", "-i", "testsrc2=s=160x120:r=25:d=2",
                    "-pix_fmt", "yuv420p", str(f)], check=True)
    monkeypatch.setenv("JARVO_MODELS_DIR", str(tmp_path / "modele"))
    _, ostrz, m = qa.kontrola_koloru(f, 2.0)
    assert "kolor: skóra niezmierzona, brak modelu twarzy (`twarze.py model`)" in ostrz
    assert m["skora_zmierzona"] is False and "twarz" not in m
    monkeypatch.setattr(kolor, "twarze_z_uwaga", lambda fr, pobierz=True: (None, None))
    _, ostrz, m = qa.kontrola_koloru(f, 2.0)
    assert m["skora_zmierzona"] is True and m["twarz"] is False and not any("skóra" in w for w in ostrz)
    monkeypatch.undo()
    tw = load_script("profiles/jarvo-wideo/scripts/twarze.py", "twarze")
    monkeypatch.setattr(tw, "Detektor", lambda: (_ for _ in ()).throw(RuntimeError("zepsuty onnxruntime")))
    import io
    import contextlib
    buf = io.StringIO()
    with contextlib.redirect_stdout(buf):
        assert kolor.main(["pomiar", str(f), "--klatek", "1"]) == 0
    assert "zepsuty onnxruntime" in json.loads(buf.getvalue())["skora_uwaga"]


def test_katalog_modeli_poza_obrazem(monkeypatch, tmp_path):
    tw = load_script("profiles/jarvo-wideo/scripts/twarze.py", "jarvo_twarze_katalog_test")
    if Path("/opt/data/jarvo").is_dir():
        pytest.skip("obraz z /opt/data/jarvo")
    monkeypatch.delenv("JARVO_MODELS_DIR", raising=False)
    monkeypatch.setattr(tw.Path, "home", classmethod(lambda cls: tmp_path))
    assert tw.katalog_modeli() == tmp_path / ".cache" / "jarvo-wideo" / "models" / "yunet"
    monkeypatch.setenv("JARVO_MODELS_DIR", str(tmp_path / "m"))
    assert tw.katalog_modeli() == tmp_path / "m" / "yunet"


def test_twarze_na_klatce_wiekszej_niz_detektor(monkeypatch):
    """Klatka o dłuższym boku ponad 640 px idzie do detektora zmniejszona (ramki 0…1 zostają), mniejsza bez zmian,
    a błąd detektora daje uwagę zamiast wyjątku."""
    np = _np()
    tw = load_script("profiles/jarvo-wideo/scripts/twarze.py", "twarze")
    widziane = []

    class Atrapa:
        def twarze(self, rgb, w, h):
            widziane.append((w, h, len(rgb)))
            return [[0.4, 0.2, 0.6, 0.5, 0.95]]

    monkeypatch.setattr(tw, "Detektor", Atrapa)
    ramki, uwaga = kolor.twarze_z_uwaga([np.full((720, 1280, 3), 0.5, np.float32), np.full((270, 480, 3), 0.5, np.float32)])
    assert uwaga is None and ramki == [[[0.4, 0.2, 0.6, 0.5]], [[0.4, 0.2, 0.6, 0.5]]]
    assert widziane == [(640, 360, 640 * 360 * 3), (480, 270, 480 * 270 * 3)]

    class Zepsuta:
        def twarze(self, rgb, w, h):
            raise ValueError("zły kształt klatki")

    monkeypatch.setattr(tw, "Detektor", Zepsuta)
    ramki, uwaga = kolor.twarze_z_uwaga([np.full((270, 480, 3), 0.5, np.float32)])
    assert ramki is None and "zły kształt klatki" in uwaga


def test_auto_podnosi_srodek_gdy_twarz_w_cieniu():
    """Twarz poniżej 0,40, a ekspozycja wraca przez przepalenia jasnego tła: auto podnosi środek (CDL power), światła
    zostają, skóra dochodzi do progu albo do limitu małych ruchów."""
    np = _np()
    img = np.full((60, 80, 3), 0.985, np.float32)                               # przepalone okno za plecami
    img[:, :40] = 0.12
    img[15:45, 10:30] = (0.42, 0.29, 0.23)                                      # twarz w cieniu
    tw = [[[10 / 80, 15 / 60, 30 / 80, 45 / 60]]]
    przed = kolor.pomiar([img], tw)["skora"]["jasnosc"]
    w = kolor.auto([img], tw)
    kroki = {k["krok"]: k["decyzja"] for k in w["kroki"]}
    assert przed < 0.40 and kroki.get("srodek") == "zostaje" and w["grade"]["srodek"][0] >= kolor.SRODEK_MIN - 1e-6
    assert w["po"]["skora"]["jasnosc"] > przed + 0.03 and w["po"]["przepalenia"] <= w["przed"]["przepalenia"] + 1
