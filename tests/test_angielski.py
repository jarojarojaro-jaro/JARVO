"""Teksty instalatora, aktualizacji i odinstalowania po angielsku (jarvo/angielski.py). Dziennik i potok zostają po
polsku: czytają je CI, `jarvo update` i panel."""
from __future__ import annotations

import ast
import io
import re
from pathlib import Path

import pytest

from jarvo import angielski

REPO = Path(__file__).resolve().parents[1]
PL = re.compile("[ąćęłńóśźżĄĆĘŁŃÓŚŹŻ]")


class Ekran(io.StringIO):
    def isatty(self) -> bool:
        return True


def _wzory(plik: str, funkcje: set[str]) -> list[str]:
    """Pierwszy argument wywołań `funkcje` w pliku; to, co wstawia f-string, jako „X”."""
    wynik = []
    for w in ast.walk(ast.parse((REPO / plik).read_text(encoding="utf-8"))):
        if not isinstance(w, ast.Call) or getattr(w.func, "attr", getattr(w.func, "id", "")) not in funkcje or not w.args:
            continue
        a = w.args[0]
        if isinstance(a, ast.Constant) and isinstance(a.value, str):
            wynik.append(a.value)
        elif isinstance(a, ast.JoinedStr):
            wynik.append("".join(x.value if isinstance(x, ast.Constant) else "X" for x in a.values))
    return wynik


@pytest.mark.parametrize("plik,klasa", [("jarvo/instalator.py", "BladInstalacji"), ("jarvo/hermes.py", "BladHermesa"),
                                        ("jarvo/flota.py", "BladFloty"), ("jarvo/aktualizacja.py", "BladAktualizacji"),
                                        ("jarvo/pobieracz.py", "BladPobierania")])
def test_kazdy_blad_ma_angielski_opis(plik, klasa):
    bledy = _wzory(plik, {klasa})
    assert bledy, "zmieniona nazwa klasy błędu?"
    assert [b for b in bledy if angielski.przetlumacz(b) is None] == []


def test_kroki_i_bledy_na_ekranie_po_angielsku(monkeypatch):
    monkeypatch.setenv("JARVO_JEZYK", "en")
    ekran, plik = Ekran(), io.StringIO()
    krok = angielski.wiersz("[#####-----]  5/18  Panel", ekran)
    assert krok.startswith("[#####-----]  5/18  ") and not PL.search(krok)
    assert angielski.wiersz("BŁĄD: serwis zatrzymany", ekran) == "ERROR: service stopped"
    # polski szczegół, którego tabela nie zna: nie na ekran, a nieznany błąd odsyła do dziennika
    assert angielski.wiersz("    zupełnie nowy szczegół, którego nikt nie przetłumaczył", ekran) is None
    assert not PL.search(angielski.wiersz("Zupełnie nowy błąd, którego nikt nie przetłumaczył", ekran))
    # wyjście obcego programu i ścieżki bez zmian
    assert angielski.wiersz("  Downloading numpy 2.3.1", ekran) == "  Downloading numpy 2.3.1"
    monkeypatch.delenv("JARVO_JEZYK")
    monkeypatch.setattr(angielski, "_systemu", lambda: "en")
    assert angielski.wiersz("serwis zatrzymany", ekran) == "service stopped"
    assert angielski.wiersz("serwis zatrzymany", plik) == "serwis zatrzymany"           # potok i dziennik po polsku


def test_jezyk_z_ustawienia_i_z_systemu(monkeypatch):
    for wartosc, jezyk in (("pl", "pl"), ("EN", "en")):
        monkeypatch.setenv("JARVO_JEZYK", wartosc)
        assert angielski.jezyk() == jezyk
    monkeypatch.setenv("JARVO_JEZYK", "klingoński")
    monkeypatch.setattr(angielski, "_systemu", lambda: "pl")
    assert angielski.jezyk() == "pl"


@pytest.mark.linux_only
@pytest.mark.parametrize("env,jezyk", [({"LANG": "pl_PL.UTF-8"}, "pl"), ({"LANG": "en_US.UTF-8"}, "en"), ({}, "en"),
                                       ({"LANG": "pl_PL.UTF-8", "LC_ALL": "de_DE.UTF-8"}, "en"),
                                       ({"LANG": "C", "LC_MESSAGES": "pl"}, "pl"), ({"LANG": "plus"}, "en")])
def test_jezyk_linuksa_jak_w_powloce(monkeypatch, env, jezyk):
    for n in ("LC_ALL", "LC_MESSAGES", "LANG", "JARVO_JEZYK"):
        monkeypatch.delenv(n, raising=False)
    for n, w in env.items():
        monkeypatch.setenv(n, w)
    angielski._systemu.cache_clear()
    try:
        assert angielski.jezyk() == jezyk
    finally:
        angielski._systemu.cache_clear()


def test_tlumaczenia_bez_polskich_liter():
    assert [en for _, en in angielski.TEKSTY if PL.search(en)] == []
