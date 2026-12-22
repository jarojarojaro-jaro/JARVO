"""Dźwięk w edytorze HQ: narastanie i wyciszanie (fadeIn / fadeOut) klipu i audio oraz pasy audio na osi.
Podgląd (43-dzwiek.js zanikGain) i eksport (afade curve=tri w edytor.build_command) mają tę samą głośność; test mierzy ją
w prawdziwym pliku z ffmpeg. Wideograf: projekt.py dodaj-audio --narastanie/--wyciszanie i dzwiek."""

from __future__ import annotations

import json
import shutil
import subprocess

import pytest

from conftest import REPO

JS = (REPO / "hq" / "web" / "src" / "43-dzwiek.js").read_text(encoding="utf-8")
HAS_NODE = bool(shutil.which("node"))


def node(prog: str):
    r = subprocess.run(["node", "-e", JS + "\n" + prog], capture_output=True, text=True)
    assert r.returncode == 0, r.stderr
    return json.loads(r.stdout)


@pytest.mark.skipif(not HAS_NODE, reason="brak node")
def test_zanik_i_pasy_w_podgladzie():
    w = node("""console.log(JSON.stringify({
      g: [[-0.1, 4, 1, 0], [0, 4, 1, 0], [0.25, 4, 1, 0], [2, 4, 1, 2], [3.5, 4, 1, 2], [4.2, 4, 0, 1], [4.2, 4, 0, 0], [1, 4, 30, 0]]
        .map(([r, d, fi, fo]) => +zanikGain(r, d, fi, fo).toFixed(4)),
      max: [zanikMax(4), zanikMax(40)],
      pasy: pasyAudio([{ id: 'm', start: 0, in: 0, out: 10 }, { id: 'l', start: 2, in: 0, out: 3 }, { id: 'e1', start: 3, in: 0, out: 1 },
                       { id: 'e2', start: 5, in: 0, out: 1 }, { id: 'e3', start: 10, in: 0, out: 1 }]),
      pusto: pasyAudio([]) }));""")
    # przed narastaniem cisza, w połowie narastania 0,25, bez zaniku pełna głośność; zanik najwyżej połowa elementu
    assert w["g"] == [0, 0, 0.25, 1, 0.25, 0, 1, 0.5]
    assert w["max"] == [2, 10]
    assert w["pasy"] == {"pas": {"m": 0, "l": 1, "e1": 2, "e2": 1, "e3": 0}, "n": 3}
    assert w["pusto"] == {"pas": {}, "n": 1}


