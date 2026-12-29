"""Powód nieudanej pracy po angielsku (hq/plugin/bledy_en.py): każde zdanie wysyłki i sesji omp z kodu ma odpowiednik,
a cudzy tekst zostaje. Zdania brane są ze źródeł, więc nowy polski powód bez tłumaczenia nie przejdzie."""
from __future__ import annotations

import ast
import re

import pytest
from conftest import REPO, load_script

B = load_script("hq/plugin/bledy_en.py", "jarvo_test_bledy_en")
PL = re.compile(r"[ąćęłńóśźż]|\b(?:nie|sesji|modelu|tury|praca)\b", re.I)


def _bledy_bez_en():
    """Stałe `komunikat` słowników błędu przebiegu, które nie mają obok `komunikat_en`."""
    drzewo = ast.parse((REPO / "hq" / "plugin" / "przebiegi.py").read_text(encoding="utf-8"))
    for w in ast.walk(drzewo):
        if isinstance(w, ast.Dict):
            d = {k.value: v for k, v in zip(w.keys, w.values) if isinstance(k, ast.Constant)}
            if "kod" in d and "komunikat" in d and "komunikat_en" not in d:
                yield from (x.value for x in ast.walk(d["komunikat"]) if isinstance(x, ast.Constant)
                            and isinstance(x.value, str) and x.value.endswith(".") and len(x.value) > 5)


def test_kazdy_powod_wysylki_i_sesji_ma_angielskie_zdanie():
    zdania = set(_bledy_bez_en())
    assert len(zdania) >= 8
    przebiegi = load_script("hq/plugin/przebiegi.py", "jarvo_test_bledy_przebiegi")
    for pl in zdania | set(przebiegi.PRZYCZYNY.values()):
        en = B.dwujezyczny({"kod": "x", "komunikat": pl})["komunikat_en"]
        assert en != pl and not PL.search(en), pl


@pytest.mark.parametrize("pl,en", [
    ("Rozmówca jest niedostępny (brak sesji).", "This contact is unavailable (no session)."),
    ("kod 1", "code 1"),
    ("proces omp skończył się w trakcie tury (kod -9); zatrzymana przez właściciela (Stop w panelu)",
     "the omp process ended during the turn (code -9); stopped by the owner (Stop in the app)"),
    ("skrzynka zatrzymana w trakcie tury; wiadomości czekają w skrzynce",
     "the inbox stopped during the turn; the messages are waiting in it"),
    ("429 rate_limit_error: usage limit", "429 rate_limit_error: usage limit"),
])
def test_zdania_skrzynki_i_cudzy_tekst(pl, en):
    assert B.po_angielsku(pl) == en


def test_podane_tlumaczenie_i_pusty_blad_zostaja():
    assert B.dwujezyczny({"kod": "a", "komunikat": "Nie", "komunikat_en": "No"}) == {"kod": "a", "komunikat": "Nie", "komunikat_en": "No"}
    assert B.dwujezyczny({"kod": "a"}) == {"kod": "a"}
