"""Ochrona zapisu (CSRF) wtyczek dashboardu: hq/plugin/ochrona.py w jarvo-hq i jarvo-wiedza (docs/HQ.md §3).

Strony agentów (:9120) i serwery deweloperskie na innych portach localhost są dla przeglądarki tą samą witryną co
dashboard, więc ciasteczko SameSite=Lax jedzie z ich formularzami. Tu: macierz reguł bez FastAPI, każda trasa zapisu
obu routerów ma ochronę (przejście po routerach), odpowiedź 403 {"blad": …}, kopia pliku w wtyczce Wiedzy i trasa
testowa /csrf-proba tylko z JARVO_E2E=1.
"""
from __future__ import annotations

import ast
import os
import re
import importlib.util
import sys

import pytest

from conftest import REPO, load_script

JSON = "application/json"


# --------------------------------------------------------------- reguły (bez FastAPI)

# --------------------------------------------------------------- kod wtyczek (bez FastAPI)

def _routery(sciezka):
    drzewo = ast.parse(sciezka.read_text(encoding="utf-8"))
    return [n for n in ast.walk(drzewo) if isinstance(n, ast.Call) and getattr(n.func, "id", "") == "APIRouter"]


# --------------------------------------------------------------- routery na żywo (FastAPI)

# trasy WebSocket nie mogą być ochrona.Trasa: przeglądarka nie wysyła nagłówka formularza, więc każda sprawdza sama
# token sesji, Host i Origin (podglad_zywo.py); nowa trasa WebSocket = dopisz ją tu po takim sprawdzeniu
WEBSOCKETY = {"jarvo-hq": {"/podglad/ws"}}


def _trasy(router):
    return [t for t in router.routes if hasattr(t, "dependant") and hasattr(t, "methods")]


def _sprawdz_router(api, nazwa):
    # każda trasa to Trasa: zwykła trasa Starlette (router.add_route, router.mount) ominęłaby route_class, a _trasy
    # (tylko trasy z .dependant) by jej nie zobaczyło
    obce = [f"{type(t).__name__} {getattr(t, 'path', '?')}" for t in api.router.routes
            if not isinstance(t, api.ochrona.Trasa) and getattr(t, "path", None) not in WEBSOCKETY.get(nazwa, ())]
    assert not obce, f"{nazwa}: trasy spoza ochrona.Trasa: {obce}"
    def _ma_ochrone(route) -> bool:
        return any(getattr(d, "call", None) is api.ochrona.wymagaj_zapisu
                   for d in getattr(getattr(route, "dependant", None), "dependencies", []))

    zapis = [t for t in _trasy(api.router) if set(t.methods) & api.ochrona.METODY_ZAPISU]
    assert zapis, f"{nazwa}: brak tras zapisu"
    bez = [f"{sorted(t.methods)} {t.path}" for t in zapis if not _ma_ochrone(t)]
    assert not bez, f"{nazwa}: trasy zapisu bez ochrony: {bez}"
    # odczyt bez ochrony (GET nie zmienia stanu) i bez metod spoza listy
    for t in _trasy(api.router):
        assert set(t.methods) <= {"GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"}, t.path
        if not set(t.methods) & api.ochrona.METODY_ZAPISU:
            assert not _ma_ochrone(t), t.path
    return zapis


def _klient(api, prefiks):
    fastapi = pytest.importorskip("fastapi")
    from fastapi.testclient import TestClient
    app = fastapi.FastAPI()
    app.include_router(api.router, prefix=prefiks)
    return TestClient(app)


def test_front_wysyla_naglowek():
    """Panel HQ wysyła X-Jarvo-Request: 1."""
    api_js = (REPO / "hq" / "web" / "src" / "10-api.js").read_text(encoding="utf-8")
    assert '"X-Jarvo-Request": "1"' in api_js
    assert api_js.count("SDK.fetchJSON(") == 1           # tylko w jsonFetch: każde zapytanie JSON z nagłówkiem
