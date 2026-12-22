"""Ochrona zapisu (CSRF) wtyczek dashboardu: hq/plugin/ochrona.py w jarvo-hq i jarvo-wiedza (docs/HQ.md §3).

Strony agentów (:9120) i serwery deweloperskie na innych portach localhost są dla przeglądarki tą samą witryną co
dashboard, więc ciasteczko SameSite=Lax jedzie z ich formularzami. Tu: macierz reguł bez FastAPI, każda trasa zapisu
obu routerów ma ochronę (przejście po routerach), odpowiedź 403 {"blad": …}, kopia pliku w wtyczce Wiedzy i trasa
testowa /csrf-proba tylko z JARVO_E2E=1.
"""
from __future__ import annotations


from conftest import REPO

JSON = "application/json"


# --------------------------------------------------------------- reguły (bez FastAPI)

# --------------------------------------------------------------- kod wtyczek (bez FastAPI)


# --------------------------------------------------------------- routery na żywo (FastAPI)

# trasy WebSocket nie mogą być ochrona.Trasa: przeglądarka nie wysyła nagłówka formularza, więc każda sprawdza sama
# token sesji, Host i Origin (podglad_zywo.py); nowa trasa WebSocket = dopisz ją tu po takim sprawdzeniu


def test_front_wysyla_naglowek():
    """Panel HQ wysyła X-Jarvo-Request: 1."""
    api_js = (REPO / "hq" / "web" / "src" / "10-api.js").read_text(encoding="utf-8")
    assert '"X-Jarvo-Request": "1"' in api_js
    assert api_js.count("SDK.fetchJSON(") == 1           # tylko w jsonFetch: każde zapytanie JSON z nagłówkiem
