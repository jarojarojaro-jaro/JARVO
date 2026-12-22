"""Regresje tras edytora HQ: GET /edit/speech bez analizy mowy zwraca 200 z pustym stanem zamiast 404,
a POST /edit/efekt bez opcjonalnego dodatku earshot zwraca 503 z komunikatem po polsku zamiast 502."""

from __future__ import annotations

import json
import os
from pathlib import Path

import pytest

import atrapy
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


def test_edit_efekt_bez_earshot_zwraca_503_i_info_earshot_false(tmp_path: Path, monkeypatch):
    """Lekka instalacja bez opcjonalnego earshot: POST /edit/efekt daje 503 z polskim komunikatem zamiast 502,
    a GET /edit/info zgłasza earshot=False (True dopiero gdy jest venv-earshot i sfx.py)."""
    narz = tmp_path / "narzedzia"
    monkeypatch.setenv("JARVO_NARZEDZIA", str(narz))
    bin_ = tmp_path / "bin"
    atrapy.program(bin_, "ffmpeg", "import sys; sys.exit(0)\n")
    atrapy.program(bin_, "ffprobe", "import json; print(json.dumps({'format': {'duration': '1.0'}, "
                                    "'streams': [{'codec_type': 'video', 'codec_name': 'h264', 'width': 320, "
                                    "'height': 240, 'r_frame_rate': '25/1'}]}))\n")
    monkeypatch.setenv("PATH", atrapy.sciezka(bin_))
    projekt = tmp_path / "hermes" / "profiles" / "jarvo-wideo" / "scripts" / "projekt.py"
    projekt.parent.mkdir(parents=True)
    projekt.write_text("# atrapa skryptu Wideografa\n", encoding="utf-8")
    api, klient = _klient_edytora(tmp_path, monkeypatch)
    film = tmp_path / "workspaces" / "klip.mp4"
    film.parent.mkdir()
    film.write_bytes(b"\0")

    info = klient.get("/api/plugins/jarvo-hq/edit/info", params={"path": str(film)})
    assert info.status_code == 200 and info.json()["earshot"] is False

    r = klient.post("/api/plugins/jarvo-hq/edit/efekt", json={"path": str(film), "rodzaj": "whoosh", "dlugosc": 0.6, "ziarno": 1})
    assert r.status_code == 503
    assert "earshot" in r.json()["detail"].lower()

    py = narz / "venv-earshot" / ("Scripts/python.exe" if os.name == "nt" else "bin/python")
    py.parent.mkdir(parents=True)
    py.write_bytes(b"")
    sfx = narz / "earshot" / "earshot" / "forge" / "sfx.py"
    sfx.parent.mkdir(parents=True)
    sfx.write_text("", encoding="utf-8")
    assert klient.get("/api/plugins/jarvo-hq/edit/info", params={"path": str(film)}).json()["earshot"] is True
