"""Powód nieudanej pracy po angielsku (hq/plugin/bledy_en.py): każde zdanie wysyłki i sesji omp z kodu ma odpowiednik,
a cudzy tekst zostaje. Zdania brane są ze źródeł, więc nowy polski powód bez tłumaczenia nie przejdzie."""
from __future__ import annotations

import ast
import re

import pytest
from conftest import REPO, load_script

B = load_script("hq/plugin/bledy_en.py", "jarvo_test_bledy_en")
PL = re.compile(r"[ąćęłńóśźż]|\b(?:nie|sesji|modelu|tury|praca|zatrzymana|przerwana|skrzynka|brak|wpis|kod|od|z)\b", re.I)


def _zdania_skrzynki(plik, funkcje=None):
    """Powody przypisywane w kodzie do `blad`, `powod` i `przerwanie`; wstawki f-stringów to „7”."""
    def napisy(w):
        if isinstance(w, ast.JoinedStr):
            yield "".join(x.value if isinstance(x, ast.Constant) else "7" for x in w.values)
        elif isinstance(w, ast.Constant):
            if isinstance(w.value, str) and len(w.value) > 5:
                yield w.value
        else:
            for x in ast.iter_child_nodes(w):
                yield from napisy(x)
    for f in ast.walk(ast.parse((REPO / plik).read_text(encoding="utf-8"))):
        if isinstance(f, ast.FunctionDef) and (funkcje is None or f.name in funkcje):
            for w in ast.walk(f):
                if isinstance(w, (ast.Assign, ast.AugAssign)):
                    cele = w.targets if isinstance(w, ast.Assign) else [w.target]
                    if any(getattr(c, "attr", getattr(c, "id", "")) in ("blad", "powod", "przerwanie") for c in cele):
                        yield from napisy(w.value)


def test_kazdy_powod_ze_skrzynki_sesji_ma_angielskie_zdanie():
    zdania = {x.strip("; ") for x in _zdania_skrzynki("jarvo/sesje_omp.py", ("padl", "zamknij", "obsluz", "petla", "pracuj"))}
    assert {"tura bez odpowiedzi", "przerwana w omp", "omp skończył się sam"} <= zdania and len(zdania) >= 8, zdania
    for pl in zdania:
        assert not PL.search(B.po_angielsku(pl)), pl
    braki = {x for x in _zdania_skrzynki("hq/plugin/omp_sesje.py") if x != "message"}
    assert "brak sesji" in braki
    for pl in braki:
        assert not PL.search(B.po_angielsku(f"Rozmówca jest niedostępny ({pl}).")), pl


def test_sygnal_z_naszego_kodu_po_angielsku_bez_polskiego_powodu():
    pl = ("proces omp skończył się w trakcie tury (kod -15); SIGTERM od sesje_omp.Rpc.zamknij (pid 7: python x): "
          "restart skrzynki, wiadomości czekają")
    assert B.po_angielsku(pl) == ("the omp process ended during the turn (code -15); SIGTERM from sesje_omp.Rpc.zamknij "
                                  "(details in the session log)")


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
