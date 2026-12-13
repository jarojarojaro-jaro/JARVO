"""Regresje tras edytora HQ: GET /edit/speech bez analizy mowy zwraca 200 z pustym stanem zamiast 404."""

from __future__ import annotations

import json
from pathlib import Path

import pytest

from conftest import load_script


def _klient_edytora(tmp_path: Path, monkeypatch):
    fastapi = pytest.importorskip("fastapi")
    from fastapi.testclient import TestClient

    for k, v in (("HERMES_HOME", str(tmp_path / "hermes")), ("JARVO_PREVIEW_PORT", "0"), ("JARVO_SHARE_KEYS", "0")):
        monkeypatch.setenv(k, v)
    api = load_script("hq/plugin/plugin_api.py", f"jarvo_test_edytor_trasy_{tmp_path.name}")
    monkeypatch.setattr(api.ROOTS, "jarvo_dir", tmp_path)
    app = fastapi.FastAPI()
    app.include_router(api.router, prefix="/api/plugins/jarvo-hq")
    klient = TestClient(app, headers={"X-Jarvo-Request": "1"})
    return api, klient


def test_edit_speech_get_bez_analizy_zwraca_200_pusty_stan(tmp_path: Path, monkeypatch):
    """Istniejący plik wideo bez zapisanej analizy .mowa.json zwraca 200 {"brak": True}; z analizą zwraca dane;
    plik spoza katalogów floty nadal 404."""
    api, klient = _klient_edytora(tmp_path, monkeypatch)
    film = tmp_path / "workspaces" / "klip.mp4"
    film.parent.mkdir()
    film.write_bytes(b"\0")

    r = klient.get("/api/plugins/jarvo-hq/edit/speech", params={"src": str(film)})
    assert r.status_code == 200 and r.json() == {"brak": True}

    mowa = {"v": 2, "duration": 4.0, "words": [], "silences": [], "plan": []}
    api.ed.speech_path(film).write_text(json.dumps(mowa), encoding="utf-8")
    r_ok = klient.get("/api/plugins/jarvo-hq/edit/speech", params={"src": str(film)})
    assert r_ok.status_code == 200 and r_ok.json() == mowa

    r_obcy = klient.get("/api/plugins/jarvo-hq/edit/speech", params={"src": "/etc/passwd"})
    assert r_obcy.status_code == 404
