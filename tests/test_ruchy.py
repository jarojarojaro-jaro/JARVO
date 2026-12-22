"""ruchy.py: losowanie ruchów z biblioteki cinetic (MIT) i tokeny.js (krzywe, sprężyny, puls, OKLab w sekundach)."""

from __future__ import annotations

import json
import random
import shutil
import subprocess
import sys

import pytest
import yaml

from conftest import REPO

sys.path.insert(0, str(REPO / "profiles/jarvo-wideo/scripts"))

SKILL = REPO / "profiles/jarvo-wideo/skills/wideo/losowanie-ruchow"
TOKENY = REPO / "profiles/jarvo-wideo/scripts/tokeny.js"


# ------------------------------------------------------------------ tokeny.js w node

def node(kod: str):
    skrypt = f"import * as K from {json.dumps(TOKENY.as_uri())};\n{kod}"
    w = subprocess.run(["node", "--input-type=module", "-e", skrypt], capture_output=True, text=True, encoding="utf-8")
    assert w.returncode == 0, w.stderr
    return json.loads(w.stdout)


@pytest.mark.skipif(not shutil.which("node"), reason="brak node")
def test_tokeny_liczby_jak_w_bibliotece():
    w = node("""
const sp = (cfg) => { let mx = 0, at = 0; for (let i = 0; i <= 240; i++) { const v = K.sprezyna(i / 60, cfg); if (v > mx) mx = v; if (Math.abs(1 - v) < 0.03 && !at) at = i; } return { mx, at }; };
console.log(JSON.stringify({
  out: [K.E.out(0.25), K.E.out(0.5)], smooth: K.E.smooth(0.5), expo: K.E.expo(0.12),
  prog: K.prog(0.15, 0, 0.3, K.E.linear), tw: K.tw(1, 0, 2, 10, 20, K.E.linear), lmix: K.lmix(1, 4, 0.5),
  snap: sp(K.SPR.snap), calm: sp(K.SPR.calm), spr0: K.spr(0.5, 1, K.SPR.firm),
  puls: [K.hitPulse(0), K.hitPulse(K.f(2)), K.hitPulse(K.f(2) + K.f(5)), K.hitPulse(K.f(33))],
  sq: K.squash(K.f(1)), mix: K.mixColor('#08965A', '#F5F6F7', 0.5), mixKoniec: K.mixColor('#000', 'rgb(255, 255, 255)', 1),
  in0: K.inertia(0, 0, 600), in1: K.inertia(0.1, 0, 600), rand: [K.rand(1), K.rand('a'), K.rand(1)],
  blur: [K.blurIn(0, 10), K.blurIn(0.6, 10), K.blurOut(0.3, 10)], st: K.stagger(2, 3, K.f(24)),
}));
""")
    assert w["out"][0] == pytest.approx(0.83, abs=0.01) and w["out"][1] == pytest.approx(0.97, abs=0.01)
    assert w["smooth"] == pytest.approx(0.5, abs=1e-3) and w["expo"] == pytest.approx(0.5, abs=0.02)
    assert w["prog"] == pytest.approx(0.5) and w["tw"] == pytest.approx(15) and w["lmix"] == pytest.approx(2)
    assert w["snap"]["mx"] == pytest.approx(1.06, abs=0.01)                 # 6% przestrzelenia (tabela biblioteki)
    assert w["calm"]["mx"] <= 1.0 and 36 <= w["calm"]["at"] <= 44         # tekst: 0% przestrzelenia, ~97% w ok. 41 kl.
    assert w["spr0"] == 0
    assert w["puls"][0] == 0 and w["puls"][1] == pytest.approx(1) and w["puls"][2] == pytest.approx(0.3679, abs=1e-3)
    assert w["puls"][3] == 0 and w["sq"]["along"] < 1 < w["sq"]["across"]
    assert w["mix"] == "rgb(147, 198, 167)" and w["mixKoniec"] == "rgb(255, 255, 255)"   # OKLab, nie szare sRGB
    assert w["in0"]["v"] == 600 and 0 < w["in1"]["x"] < w["in1"]["total"]
    assert w["rand"][0] == w["rand"][2] and 0 <= w["rand"][1] < 1
    assert w["blur"] == [10, 0, 0] and w["st"] == pytest.approx(0.4)


def test_katalog_tanich_chwytow_bez_zakazow_koloru_i_kroju():
    """Katalog dla krytyka (za cinetic taste-and-slop): ID jednoznaczne w 12 grupach, podpięty w kontroli,
    a zakazy kolorów i krojów biblioteki tylko w akapicie „Czego tu nie ma”."""
    import re
    kw = REPO / "profiles/jarvo-wideo/skills/wideo/kontrola-wideo"
    tekst = (kw / "references/tanie-chwyty.md").read_text(encoding="utf-8")
    ids = re.findall(r"^- \*\*([A-L]\d+) ", tekst, flags=re.M)
    assert len(ids) == len(set(ids)) >= 90 and {i[0] for i in ids} == set("ABCDEFGHIJKL")
    for grupa in "ABCDEFGHIJKL":                                          # numeracja w grupie bez dziur
        nr = [int(i[1:]) for i in ids if i[0] == grupa]
        assert nr == list(range(1, len(nr) + 1)), grupa
    poza = tekst.split("**Czego tu nie ma (świadomie):**")
    assert len(poza) == 2
    reszta = poza[0] + poza[1].split("\n\n", 1)[1]
    for zakaz in ("szeryf", "kursyw", "pomarańcz", "fiolet", "neon", "beż", "szkło"):
        assert zakaz not in reszta.lower(), zakaz
    skill = (kw / "SKILL.md").read_text(encoding="utf-8")
    assert "references/tanie-chwyty.md" in skill and "tanie-chwyty.md" in (kw / "references/zakazane.md").read_text(encoding="utf-8")
