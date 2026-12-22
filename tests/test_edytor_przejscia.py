"""Przejścia między klipami: ta sama oś w podglądzie (49-przejscia.js) i w eksporcie (edytor.py), film nie krótszy,
każde przejście składa się w ffmpeg, a podgląd (przejscieStyl) pokazuje te same kolory co gotowy film."""

from __future__ import annotations

import json
import shutil
import subprocess
from pathlib import Path

import pytest

from conftest import REPO, load_script

JS = (REPO / "hq" / "web" / "src" / "49-przejscia.js").read_text(encoding="utf-8")
HAS_NODE = bool(shutil.which("node"))
HAS_FF = bool(shutil.which("ffmpeg") and shutil.which("ffprobe"))


def node(prog: str):
    r = subprocess.run(["node", "-e", JS + "\n" + prog], capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    return json.loads(r.stdout)


def klip(a, b, tr=None, speed=1, src="a.mp4"):
    c = {"src": src, "in": a, "out": b, "speed": speed}
    if tr is not None:
        c["transition"] = tr
    return c


OSIE = [
    # 30 fps: 0,5 s → 16 klatek (parzysta liczba), ostatni klip bez przejścia mimo pola
    ([klip(0, 2, {"type": "fade", "dur": 0.5}), klip(0, 3, {"type": "blur"})], 30),
    # krótszy sąsiad (0,3 s) ogranicza przejście; tempo 2× skraca klip na osi
    ([klip(0, 4, {"type": "slideleft", "dur": 2}), klip(1, 1.3), klip(0, 4, {"type": "zoomin", "dur": 1.2}, speed=2), klip(0, 1)], 25),
    # zła nazwa, pusta długość, za krótko na 2 klatki, długość spoza zakresu
    ([klip(0, 2, {"type": "dissolve"}), klip(0, 2, {"type": "fade", "dur": None}), klip(0, 0.05, {"type": "fade"}),
      klip(0, 9, {"type": "circleopen", "dur": 99}), klip(0, 9)], 24),
    ([klip(0, 2, {"type": "pixelize", "dur": "0.3"}), klip(0, 2, {"type": "fadewhite", "dur": 0.1}), klip(0, 2)], 60),
]


def test_okno_przejscia_na_srodku_ciecia():
    if not HAS_NODE:
        pytest.skip("brak node")
    r = node("""const segs = [{start: 0, end: 2}, {start: 2, end: 5}, {start: 5, end: 6}];
const trs = [{type: "fade", d: 1}, null, null];
console.log(JSON.stringify([1.4, 1.5, 2, 2.49, 2.5, 4.9].map((t) => przejscieW(segs, trs, t))));""")
    assert r[0] is None and r[1]["q"] == pytest.approx(0) and r[2]["q"] == pytest.approx(0.5)
    assert r[3]["q"] == pytest.approx(0.99) and r[4] is None and r[5] is None
    assert r[2]["i"] == 0 and r[2]["T"] == 2


def test_styl_css_warstw():
    if not HAS_NODE:
        pytest.skip("brak node")
    r = node("""console.log(JSON.stringify([
  przejscieCss(przejscieStyl("slideleft", 0.25).a, 10), przejscieCss(przejscieStyl("wipeleft", 0.25).b, 10),
  przejscieCss(przejscieStyl("blur", 0.5).a, 20), przejscieCss(przejscieStyl("circleopen", 0.5).b, 10).maskImage.slice(0, 40),
  przejscieStyl("pixelize", 0.5).piksel, przejscieStyl("fadewhite", 0.3).tlo, przejscieStyl("zoomin", 0.2).a.sc > 1]));""")
    assert r[0]["transform"] == "translate(-25%, 0%)" and r[0]["opacity"] == ""
    assert r[1]["clipPath"] == "inset(0% 0% 0% 75%)"
    assert r[2]["filter"] == "blur(10px)"
    assert r[3].startswith("radial-gradient(circle farthest-corner")
    assert r[4] == pytest.approx(0.05) and r[5] == "#fff" and r[6] is True


# ------------------------------------------------------------------ prawdziwy eksport

def _media(tmp: Path) -> dict[str, Path]:
    """A: lewa połowa czerwona, prawa zielona (dźwięk 440 Hz); B: niebieska / żółta (660 Hz); 200×200, 25 fps, 3 s."""
    def zrob(name, c1, c2, f):
        subprocess.run(["ffmpeg", "-loglevel", "error", "-y", "-f", "lavfi", "-i", f"color={c1}:s=100x200:d=3:r=25",
                        "-f", "lavfi", "-i", f"color={c2}:s=100x200:d=3:r=25", "-f", "lavfi", "-i", f"sine=f={f}:d=3",
                        "-filter_complex", "[0][1]hstack,format=yuv420p[v]", "-map", "[v]", "-map", "2:a", "-shortest",
                        str(tmp / name)], check=True)
        return tmp / name
    return {"a": zrob("a.mp4", "red", "green", 440), "b": zrob("b.mp4", "blue", "yellow", 660)}


def _klatki(film: Path, nr: list[int]) -> dict[int, bytes]:
    out = {}
    for k in nr:
        out[k] = subprocess.run(["ffmpeg", "-loglevel", "error", "-i", str(film), "-vf", f"select=eq(n\\,{k}),format=rgb24",
                                 "-frames:v", "1", "-f", "rawvideo", "-"], capture_output=True, check=True).stdout
    return out


# podgląd (przejscieStyl w przeglądarce) = film: kolory w siatce punktów klatki w środku przejścia
RASTER_JS = r"""
const KOL = { a: [[255, 0, 0], [0, 128, 0]], b: [[0, 0, 255], [255, 255, 0]] };
function warstwa(o, kol, u, v) {               // [r,g,b,alfa] warstwy w punkcie ekranu (u,v)
  const sc = o.sc || 1, cu = (u - (o.dx || 0) - 0.5) / sc + 0.5, cv = (v - (o.dy || 0) - 0.5) / sc + 0.5;
  if (cu < 0 || cu >= 1 || cv < 0 || cv >= 1) return [0, 0, 0, 0];
  let al = o.op === undefined ? 1 : o.op;
  if (o.clip) { const [t, r, b, l] = o.clip; if (cv < t || cu >= 1 - r || cv >= 1 - b || cu < l) return [0, 0, 0, 0]; }
  if (o.mask) {
    const x = o.mask.lin ? cu : Math.hypot(cu - 0.5, cv - 0.5) / Math.hypot(0.5, 0.5);
    const v2 = o.mask.lin || o.mask.rad, k = Math.min(9.999, Math.max(0, x * 10)), i = Math.floor(k);
    al *= v2[i] + (v2[i + 1] - v2[i]) * (k - i);
  }
  return [...kol[cu < 0.5 ? 0 : 1], al];
}
function kolor(typ, q, u, v) {
  const s = przejscieStyl(typ, q), tlo = s.tlo === "#fff" ? [255, 255, 255] : [0, 0, 0];
  let c = tlo;
  for (const [o, kol] of [[s.a, KOL.a], [s.b, KOL.b]]) {
    const [r, g, b, al] = warstwa(o, kol, u, v);
    c = [r * al + c[0] * (1 - al), g * al + c[1] * (1 - al), b * al + c[2] * (1 - al)];
  }
  return c;
}
const pyt = JSON.parse(process.argv[1]);
console.log(JSON.stringify(pyt.map(([typ, q, u, v]) => [-0.03, 0, 0.03].flatMap((e) => [kolor(typ, q, u + e, v), kolor(typ, q, u, v + e)]))));
"""

# (typ, klatki w oknie 1 s przy 25 fps: q = k/25, zakresy u pominięte: rozmycie przy granicy kolorów)
PODGLAD = [("fade", [6, 19], []), ("fadeblack", [3, 6, 19], []), ("fadewhite", [6, 19], []), ("slideleft", [6, 19], []),
           ("slideright", [6], []), ("slideup", [6, 19], []), ("slidedown", [6], []), ("coverleft", [6, 19], []),
           ("coverright", [6], []), ("wipeleft", [6, 19], []), ("wiperight", [6, 19], []), ("smoothleft", [6, 13, 19], []),
           ("circleopen", [6, 13, 19], []), ("zoomin", [6], []), ("pixelize", [6, 19], []), ("blur", [6, 19], [(0.36, 0.64)])]


def test_ciecie_zostawia_przejscie_na_prawej_czesci():
    """Tnij (split) i wycinanie mowy (cutTimeline) w edytorze: przejście zostaje tylko na ostatnim kawałku klipu."""
    src = (REPO / "hq" / "web" / "src" / "45-edytor.js").read_text(encoding="utf-8")
    assert "[{ ...c, out: cut, transition: undefined }, right]" in src
    assert "transition: k === pieces.length - 1 ? s.c.transition : undefined" in src
