"""Klucz API dla jednej sesji omp z „Dodaj model” (hq/plugin/klucze_omp.py, docs/HQ.md „Klucz API dla sesji omp”):
sprawdzony klucz ląduje w sejfie (plik 600) i w `panel.sekrety` wpisu sesji bez wartości w sesje.json, models.yml dostaje
tylko nazwę zmiennej, odpowiedź i dziennik nie niosą klucza, zły klucz (401) niczego nie zapisuje, skrzynka widzi nowy
klucz przed turą; wybierak modeli sesji omp ma sesję (formularz klucza), a rozmowa z Hermesem nie (stara sekcja)."""
from __future__ import annotations

import asyncio
import io
import json
import os
import stat
import urllib.error
from pathlib import Path
from types import SimpleNamespace

import pytest

pytest.importorskip("fastapi")
pytest.importorskip("httpx")

from fastapi import APIRouter, FastAPI  # noqa: E402
from fastapi.testclient import TestClient  # noqa: E402

import test_silnik_rozmow as T  # noqa: E402
from conftest import load_script  # noqa: E402
from test_komendy import _watek_po_turze, _wpis_omp, swiat  # noqa: E402,F401

M, P = T.M, T.P
# udawany klucz składany z kawałków (w repo nie ma napisu wyglądającego jak klucz)
KLUCZ = "-".join(["sk", "proba", "panel"]) + "Q7" * 14
MODELS_YML = """# zapasowy klucz właściciela: komentarz ma zostać
providers:
  anthropic-api:
    baseUrl: https://api.anthropic.com
    api: anthropic-messages
    auth: apiKey
    apiKey: "!cat /home/jaro/.secrets/anthropic-api"
    models:
      - id: claude-opus-5-5
        name: Claude Opus 5.5 (klucz API)
"""


class Odpowiedz(io.BytesIO):
    def __enter__(self):
        return self

    def __exit__(self, *a):
        self.close()


class Dostawca:
    """Atrapa urlopen: zapamiętuje zapytania, odpowiada JSON-em albo kodem HTTP."""

    def __init__(self, kod: int = 200, dane: dict | None = None):
        self.kod, self.dane, self.zapytania = kod, dane or {"data": []}, []

    def __call__(self, req, timeout=None):
        self.zapytania.append({"url": req.full_url, "naglowki": dict(req.header_items())})
        if self.kod != 200:
            raise urllib.error.HTTPError(req.full_url, self.kod, "Unauthorized", {}, None)
        return Odpowiedz(json.dumps(self.dane).encode())


def _bez_klucza(s, odp) -> None:
    assert KLUCZ not in odp.text
    assert not any(KLUCZ in x for x in s.logi)
    assert KLUCZ not in (s.konfig / "sesje.json").read_text(encoding="utf-8")
    assert KLUCZ not in s.yml.read_text(encoding="utf-8")


def test_rozmowa_z_hermesem_bez_sesji_omp(swiat):  # noqa: F811
    """Rozmowa z agentem Hermesa: opcje bez `sesja`, więc „Dodaj model” prowadzi do sekcji Model w Ustawieniach."""
    wid, _ = _watek_po_turze(swiat)
    o = swiat.k.get(f"{P}/rozmowy/{wid}/opcje").json()["opcje"]
    assert o["zaplecze"] == "hermes" and o["sesja"] is None


# ----------------------------------------------------------------------------------------- logowanie subskrypcją
# atrapa `omp --mode rpc` z logowaniem jak omp 19.4.8 (omp://rpc.md „Login”): Anthropic daje link, potem pole na kod
# (zły kod = błąd logowania), ChatGPT kod urządzenia w instrukcji i sukces po chwili; wklejona wartość ląduje w pliku
OMP_LOGOWANIE = r'''
import json, os, sys, time
from pathlib import Path
k = Path(os.environ["ATRAPA_LOGOWANIA"])
(k / "argv.json").write_text(json.dumps(sys.argv[1:]))
def e(**z): print(json.dumps(z), flush=True)
e(type="ready", protocolVersion=1)
for linia in sys.stdin:
    r = json.loads(linia)
    if r.get("type") == "get_login_providers":
        e(id=r["id"], type="response", command="get_login_providers", success=True, data={"providers": [
            {"id": "anthropic", "name": "Anthropic (Claude Pro/Max)", "available": True, "authenticated": False},
            {"id": "openai-codex-device", "name": "ChatGPT", "available": True, "authenticated": True},
            {"id": "github-copilot", "name": "GitHub Copilot", "available": True, "authenticated": False}]})
    elif r.get("type") == "login" and r["providerId"] == "anthropic":
        e(type="extension_ui_request", id="u1", method="open_url", url="https://claude.ai/oauth/authorize?x=1",
          launchUrl="http://localhost:54545/launch", instructions="Complete login in your browser.")
        e(type="extension_ui_request", id="u2", method="notify", message="Waiting for you to finish in the browser…")
        e(type="extension_ui_request", id="u3", method="input", title="Paste the authorization code (or full redirect URL):")
        odp = json.loads(sys.stdin.readline())
        (k / "wklejone").write_text(odp.get("value", ""))
        if odp.get("id") == "u3" and odp.get("value") == "dobry#kod":
            e(id=r["id"], type="response", command="login", success=True, data={"providerId": "anthropic"})
        else:
            e(id=r["id"], type="response", command="login", success=False, error="Invalid authorization code")
    elif r.get("type") == "login":
        e(type="extension_ui_request", id="u1", method="open_url", url="https://auth.openai.com/codex/device",
          instructions="Enter code: AB12-CD345")
        time.sleep(0.5)
        e(id=r["id"], type="response", command="login", success=True, data={"providerId": r["providerId"]})
'''


