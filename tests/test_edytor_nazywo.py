"""Podgląd pracy Wideografa na żywo (docs/HQ.md „Edytor filmów”): trasa stanu GET /edit/nazywo (edytor.NaZywo,
plugin_api.edit_nazywo) na katalogu zadania z pustych plików toru nagrań, odmowa ścieżek spoza zadania, pamięć po
mtime bez podprocesów, blokada zapisu w katalogu pracującego zadania i czysta logika trybu na żywo (45-nazywo.js)."""

from __future__ import annotations

import json
import os
import shutil
import subprocess

import pytest

from conftest import REPO

HAS_NODE = bool(shutil.which("node"))
# kolejność plików z prawdziwego przebiegu toru (t_d9f814cb, 4.12): nazwa → etap


# ------------------------------------------------------------------ trasa wtyczki: kanban.db, korzenie, zapis


# ------------------------------------------------------------------ 45-nazywo.js: czysta logika w node

JS = "\n".join((REPO / "hq" / "web" / "src" / n).read_text(encoding="utf-8") for n in ("47-ciecie.js", "45-nazywo.js"))
UKLAD = "function layoutClips(cl) { let t = 0; return cl.map((c) => { const s = t; t += (c.out - c.in) / (c.speed || 1); return { c, start: s, end: t }; }); }\n"


def node(prog: str):
    r = subprocess.run(["node", "-"], input=UKLAD + JS + "\n" + prog, capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    return json.loads(r.stdout)


@pytest.mark.skipif(not HAS_NODE, reason="brak node")
def test_js_biezacy_etap_najnowszy_film_os_i_mowa():
    out = node("""
      const E = (id, czas, n = 1) => ({ id, czas, pliki: Array(n).fill(id) });
      const etapy = [E("stabilizacja", 10), E("ciecie", 30), E("kolor", 20), E("kadr", 0, 0)];
      const a = { path: "/a.mp4", mtime: 1 }, b = { path: "/b.mp4", mtime: 2 }, b2 = { path: "/b.mp4", mtime: 3 };
      const edl = { zrodlo: "/s.mp4", dlugosc: 10, slowa: [[0, 1, "raz"], [2, 3, "yyy"], [4, 5, "dwa"]],
        segmenty: [[0, 1.5], [3.5, 10]], decyzje: [{ id: 1, rodzaj: "wypelniacz", slowa: [1, 1], od: 1.5, do: 3.5, aktywna: true },
          { id: 2, rodzaj: "cisza", od: 6, do: 7, aktywna: false }] };
      const m = nzMowa(edl);
      console.log(JSON.stringify({
        biez: nzBiezacy(etapy, true), poKoncu: nzBiezacy(etapy, false), pusto: nzBiezacy([E("kadr", 0, 0)], true),
        start: nzWybierzFilm(null, a, false), stoi: nzWybierzFilm(a, b, false), gra: nzWybierzFilm(a, b, true),
        ten: nzWybierzFilm(b, b, true), nadpisany: nzWybierzFilm(b, b2, true), brak: nzWybierzFilm(a, null, false),
        os: nzOs(edl), slowa: slowaTekstu(layoutClips(m.clips), m.mowy, m.lista).map((x) => [x.text, x.t, x.dec]),
        tylkoMowa: nzMowa(null, { duration: 5, words: [[0, 1, "x"]] }).clips[0].out, nic: nzMowa(null, null) }));
    """)
    assert out["biez"] == 1 and out["poKoncu"] == -1 and out["pusto"] == -1
    assert out["start"] == {"pokaz": {"path": "/a.mp4", "mtime": 1}, "nowszy": None}
    assert out["stoi"]["pokaz"]["path"] == "/b.mp4" and out["stoi"]["nowszy"] is None
    assert out["gra"]["pokaz"]["path"] == "/a.mp4" and out["gra"]["nowszy"]["path"] == "/b.mp4"   # bez przerywania
    assert out["ten"]["nowszy"] is None and out["nadpisany"]["nowszy"]["mtime"] == 3
    assert out["brak"]["pokaz"]["path"] == "/a.mp4"
    assert out["os"]["zostaje"] == [{"x": 0, "w": 15}, {"x": 35, "w": 65}]
    assert out["os"]["wyciete"] == [{"x": 15, "w": 20, "rodzaj": "wypelniacz"}]
    assert out["slowa"] == [["raz", 0, None], ["yyy", None, 1], ["dwa", 2, None]]
    assert out["tylkoMowa"] == 5 and out["nic"] is None
