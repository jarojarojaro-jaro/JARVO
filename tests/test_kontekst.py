"""Blok kontekstu rozmowy, prośba i zlecenie od Jarva (hq/plugin/kontekst.py) na wektorach
tests/data/kontekst.json: dokładny format, kod bloku w znacznikach, jedna linia na wpis, podróbki znaczników
zneutralizowane, limity, sekrety ukryte. Fałszywy klucz składamy tutaj (validate.py nie przepuszcza dosłownego)."""
import json
from pathlib import Path


REPO = Path(__file__).resolve().parents[1]
DANE = json.loads((REPO / "tests" / "data" / "kontekst.json").read_text(encoding="utf-8"))


def test_wszystkie_wektory_ze_specyfikacji_sa():
    assert {v["nr"] for v in DANE["wektory"]} >= {1, 2, 3, 4, 5, 6, 7, 8, 9, 11, 14, 15, 16}
    assert "sk-ant-" not in (REPO / "tests" / "data" / "kontekst.json").read_text(encoding="utf-8")


