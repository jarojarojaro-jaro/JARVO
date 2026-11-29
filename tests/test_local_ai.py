"""`jarvo local-ai`: własne modele (llama-swap na GPU) jako dostawca Hermesa „Local AI” we wszystkich profilach."""
from __future__ import annotations

import io
import json
import time

from jarvo import flota, local_ai, sciezki, telefon
from jarvo.sciezki import Uklad

LISTA = {"data": [
    {"id": "qwen3.8-27b", "context_length": 262144},
    {"id": "inkling-2-mini", "meta": {"n_ctx": 696969}},
    {"id": "bez-okna"}]}


def _uklad(tmp_path) -> Uklad:
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "root")})
    u.stan.mkdir(parents=True)
    return u


def test_modele_z_listy_z_oknem_kontekstu(monkeypatch):
    """29.11: llama-swap bez okna w liście dawał w panelu 128k; okno z context_length albo meta.n_ctx."""
    monkeypatch.setattr(local_ai.urllib.request, "urlopen", lambda url, timeout: io.BytesIO(json.dumps(LISTA).encode()))
    assert local_ai.modele("http://x/v1") == {"qwen3.8-27b": {"context_length": 262144},
                                              "inkling-2-mini": {"context_length": 696969}, "bez-okna": {}}

    def pada(url, timeout):
        raise OSError("serwer wyłączony")

    monkeypatch.setattr(local_ai.urllib.request, "urlopen", pada)
    assert local_ai.modele("http://x/v1") == {}


def test_wpis_trafia_do_wszystkich_profili_tylko_po_wlaczeniu(tmp_path, monkeypatch):
    u = _uklad(tmp_path)
    monkeypatch.setattr(local_ai, "modele", lambda adres, czas=3.0: {"qwen3.8-27b": {"context_length": 262144}})
    assert "providers.local-ai" not in flota.ustawienia_profili(u, ["jarvo"])["wszystkie"]
    (u.stan / local_ai.PLIK).write_text(json.dumps({"wlaczony": True, "nazwa": "Local AI", "adres": local_ai.ADRES}))
    w = flota.ustawienia_profili(u, ["jarvo"])["wszystkie"]["providers.local-ai"]
    assert w == {"name": "Local AI", "base_url": local_ai.ADRES, "api_mode": "chat_completions", "discover_models": True,
                 "enabled": True, "models": {"qwen3.8-27b": {"context_length": 262144}}}
    (u.stan / local_ai.PLIK).write_text(json.dumps({"wlaczony": False}))
    assert flota.ustawienia_profili(u, ["jarvo"])["wszystkie"]["providers.local-ai"]["enabled"] is False


def test_restart_bramy_czeka_na_rozmowe_w_toku(tmp_path, monkeypatch, capsys):
    """29.11: restart po `jarvo local-ai on` przerwał turę Jarva, bo patrzył tylko na karty kanbana."""
    u = _uklad(tmp_path)
    monkeypatch.setattr(telefon, "karty_w_toku", lambda u_: [])
    restarty = []
    monkeypatch.setattr(telefon, "zrestartuj_brame", lambda u_: restarty.append(1) or "zrestartowana")
    praca = u.dane / "jarvo" / "state" / "praca.json"
    praca.parent.mkdir(parents=True)
    praca.write_text(json.dumps({"aktywne": 1, "opis": ["Jarvo: rozmowa"], "at": time.time()}))
    assert telefon.restart_gdy_wolno(u, "Local AI") == 0 and not restarty
    assert "trwa praca (Jarvo: rozmowa)" in capsys.readouterr().out
    praca.write_text(json.dumps({"aktywne": 1, "opis": ["s:op: rozmowa"], "at": time.time()}))   # sesja omp bez bramy
    assert telefon.restart_gdy_wolno(u, "Local AI") == 0 and restarty == [1]
