"""Parser wzmianek @uchwyt (hq/plugin/wzmianki.py) i jego bliźniak w przeglądarce (hq/web/src/12-wzmianki.js):
te same wektory z tests/data/wzmianki.json w Pythonie i w node, zgodność listy agentów z fleet.yaml, brak
przyklejonego adresata (sekwencje), składanie polskich znaków i słowa zarezerwowane wspólne z walidatorem."""
import json
import re
import shutil
import subprocess
from pathlib import Path

import pytest

from conftest import load_script

REPO = Path(__file__).resolve().parents[1]
NODE = shutil.which("node")
WEKTORY = json.loads((REPO / "tests" / "data" / "wzmianki.json").read_text(encoding="utf-8"))
JS = REPO / "hq" / "web" / "src" / "12-wzmianki.js"
POLA = ("adresaci", "bezposrednio", "tresc", "wiodace", "ostrzezenia")


def _przypadki():
    for v in WEKTORY["wektory"]:
        for i, krok in enumerate(v.get("sekwencja") or [v]):
            yield pytest.param(v, krok, id=f"{v['nr']}.{i}")


def test_js_ma_jedna_nazwe_na_poziomie_pakietu():
    """Pliki hq/web/src/*.js dzielą jedno IIFE: parser wystawia tylko `Wzmianki`."""
    tekst = JS.read_text(encoding="utf-8")
    nazwy = re.findall(r"^(?:const|let|var|function|class)\s+([A-Za-z_$][\w$]*)", tekst, re.M)
    assert nazwy == ["Wzmianki"]
    inne = [p for p in (REPO / "hq" / "web" / "src").glob("*.js") if p != JS]
    assert not any(re.search(r"^(?:const|let|var|function|class)\s+Wzmianki\b", p.read_text(encoding="utf-8"), re.M)
                   for p in inne)
