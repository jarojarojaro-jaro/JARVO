"""Blok kontekstu rozmowy, prośba i zlecenie od Jarva (hq/plugin/kontekst.py) na wektorach
tests/data/kontekst.json: dokładny format, kod bloku w znacznikach, jedna linia na wpis, podróbki znaczników
zneutralizowane, limity, sekrety ukryte. Fałszywy klucz składamy tutaj (validate.py nie przepuszcza dosłownego)."""
import json
import re
from pathlib import Path

import pytest

from conftest import load_script

REPO = Path(__file__).resolve().parents[1]
DANE = json.loads((REPO / "tests" / "data" / "kontekst.json").read_text(encoding="utf-8"))
KLUCZ = "sk-ant-api03-" + "Q9w8E7r6" * 6


def rozwin(x):
    """{{KLUCZ}} → fałszywy klucz; {"powtorz": s, "razy": n, "dopisz"?: t} → s*n + t."""
    if isinstance(x, dict):
        if "powtorz" in x:
            return x["powtorz"] * x["razy"] + x.get("dopisz", "")
        return {k: rozwin(v) for k, v in x.items()}
    if isinstance(x, list):
        return [rozwin(v) for v in x]
    if isinstance(x, str):
        return x.replace("{{KLUCZ}}", KLUCZ)
    return x


def _seria_kontekstu(s):
    tekst = s["tekst"]
    return [{"ts": s["od"] + i * s["krok"], "rodzaj": "agent", "agent": s["agent"],
             "tekst": (f"{tekst} {i + 1} " + "bla " * s["dlugosc"])[:s["dlugosc"]]} for i in range(s["razy"])]


def _przypadki():
    for v in DANE["wektory"]:
        for i, wariant in enumerate(v.get("warianty") or [v]):
            yield pytest.param(v, wariant, id=f"{v['nr']}.{i}")


def test_wszystkie_wektory_ze_specyfikacji_sa():
    assert {v["nr"] for v in DANE["wektory"]} >= {1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 14, 15, 16}
    assert "sk-ant-" not in (REPO / "tests" / "data" / "kontekst.json").read_text(encoding="utf-8")


