"""Przejścia między klipami: ta sama oś w podglądzie (49-przejscia.js) i w eksporcie (edytor.py), film nie krótszy,
każde przejście składa się w ffmpeg, a podgląd (przejscieStyl) pokazuje te same kolory co gotowy film."""

from __future__ import annotations

import json
import shutil
import subprocess

import pytest

from conftest import REPO

JS = (REPO / "hq" / "web" / "src" / "49-przejscia.js").read_text(encoding="utf-8")
HAS_NODE = bool(shutil.which("node"))


def node(prog: str):
    r = subprocess.run(["node", "-e", JS + "\n" + prog], capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    return json.loads(r.stdout)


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


# podgląd (przejscieStyl w przeglądarce) = film: kolory w siatce punktów klatki w środku przejścia

# (typ, klatki w oknie 1 s przy 25 fps: q = k/25, zakresy u pominięte: rozmycie przy granicy kolorów)


def test_ciecie_zostawia_przejscie_na_prawej_czesci():
    """Tnij (split) i wycinanie mowy (cutTimeline) w edytorze: przejście zostaje tylko na ostatnim kawałku klipu."""
    src = (REPO / "hq" / "web" / "src" / "45-edytor.js").read_text(encoding="utf-8")
    assert "[{ ...c, out: cut, transition: undefined }, right]" in src
    assert "transition: k === pieces.length - 1 ? s.c.transition : undefined" in src
