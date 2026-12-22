"""Podgląd pracy Wideografa na żywo (docs/HQ.md „Edytor filmów”): trasa stanu GET /edit/nazywo (edytor.NaZywo,
plugin_api.edit_nazywo) na katalogu zadania z pustych plików toru nagrań, odmowa ścieżek spoza zadania, pamięć po
mtime bez podprocesów, blokada zapisu w katalogu pracującego zadania i czysta logika trybu na żywo (45-nazywo.js)."""

from __future__ import annotations

import asyncio
import json
import os
import shutil
import sqlite3
import subprocess
import time
from pathlib import Path

import pytest

from conftest import REPO, load_script

HAS_NODE = bool(shutil.which("node"))
EDL = {"zrodlo": "/x/stabilne.mp4", "dlugosc": 42.0, "slowa": [[0, 1, "a"], [1, 2, "b"]], "decyzje": [], "segmenty": [[0, 42.0]],
       "wynik": {"przed_s": 42.01, "po_s": 31.53, "wyciete_s": 10.48, "ciec": 6}}
# kolejność plików z prawdziwego przebiegu toru (t_d9f814cb, 4.12): nazwa → etap
TOR = [("start.txt", None), ("stabilne.mp4", "stabilizacja"), ("arkusz-ruch.jpg", "stabilizacja"),
       ("stabilne.mowa.json", "ciecie"), ("stabilne.auto.srt", "ciecie"), ("edl.json", "ciecie"), ("ciecie-ciecia", "ciecie"),
       ("ciecie.mp4", "ciecie"), ("ciecie.slowa.json", "ciecie"), ("ciecie.mowa.json", "ciecie"), ("grade.json", "kolor"),
       ("kolor-arkusz.jpg", "kolor"), ("kolor.mp4", "kolor"), ("f1.png", None), ("pion-rozmyte.mp4", "kadr"),
       ("arkusz-pion.jpg", "kadr"), ("pion-przytnij.mp4", "kadr"), ("pion-dzwiek.mp4", "glosnosc"),
       ("pion-dzwiek.napisy.mp4", "napisy"), ("wstawka.mp4", "plik:wstawka.mp4"), ("qa", "kontrola"),
       ("ciecie.edycja.json", "ciecie")]


def tor(film: Path, n: int | None = None, teraz: float | None = None) -> list[str]:
    """Pierwsze n plików toru w katalogu filmu, puste, z mtime co 10 s (ostatni `teraz`, gdy podany)."""
    film.mkdir(parents=True, exist_ok=True)
    pliki = TOR[:n] if n else TOR
    t0 = (teraz or time.time() - 1000) - 10 * (len(pliki) - 1)
    for i, (nazwa, _) in enumerate(pliki):
        p = film / nazwa
        if nazwa in ("qa", "ciecie-ciecia"):
            p.mkdir(exist_ok=True)
        else:
            p.write_text(json.dumps(EDL) if nazwa == "edl.json" else "", encoding="utf-8")
        os.utime(p, (t0 + 10 * i, t0 + 10 * i))
    return [x for x, _ in pliki]


# ------------------------------------------------------------------ trasa wtyczki: kanban.db, korzenie, zapis

def _zadania(api, *wiersze):
    db = sqlite3.connect(api.HOME / "kanban.db")
    db.execute("CREATE TABLE IF NOT EXISTS tasks (id TEXT PRIMARY KEY, status TEXT, assignee TEXT, workspace_path TEXT)")
    db.executemany("INSERT OR REPLACE INTO tasks VALUES (?, ?, ?, ?)", wiersze)
    db.commit()
    db.close()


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
