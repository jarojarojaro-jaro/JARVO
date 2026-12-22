"""Klucz API dla jednej sesji omp z „Dodaj model” (hq/plugin/klucze_omp.py, docs/HQ.md „Klucz API dla sesji omp”):
sprawdzony klucz ląduje w sejfie (plik 600) i w `panel.sekrety` wpisu sesji bez wartości w sesje.json, models.yml dostaje
tylko nazwę zmiennej, odpowiedź i dziennik nie niosą klucza, zły klucz (401) niczego nie zapisuje, skrzynka widzi nowy
klucz przed turą; wybierak modeli sesji omp ma sesję (formularz klucza), a rozmowa z Hermesem nie (stara sekcja)."""
from __future__ import annotations

import json

import pytest

pytest.importorskip("fastapi")
pytest.importorskip("httpx")


import test_silnik_rozmow as T  # noqa: E402
from test_komendy import _watek_po_turze, swiat

M, P = T.M, T.P
# udawany klucz składany z kawałków (w repo nie ma napisu wyglądającego jak klucz)


def test_rozmowa_z_hermesem_bez_sesji_omp(swiat):  # noqa: F811
    """Rozmowa z agentem Hermesa: opcje bez `sesja`, więc „Dodaj model” prowadzi do sekcji Model w Ustawieniach."""
    wid, _ = _watek_po_turze(swiat)
    o = swiat.k.get(f"{P}/rozmowy/{wid}/opcje").json()["opcje"]
    assert o["zaplecze"] == "hermes" and o["sesja"] is None


# ----------------------------------------------------------------------------------------- logowanie subskrypcją
# atrapa `omp --mode rpc` z logowaniem jak omp 19.4.8 (omp://rpc.md „Login”): Anthropic daje link, potem pole na kod
# (zły kod = błąd logowania), ChatGPT kod urządzenia w instrukcji i sukces po chwili; wklejona wartość ląduje w pliku


