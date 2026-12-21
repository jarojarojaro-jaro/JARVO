"""`jarvo local-ai`: własne modele (llama-swap na GPU) jako dostawca Hermesa „Local AI” we wszystkich profilach."""
from __future__ import annotations

import http.server
import json
import threading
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


def test_modele_z_listy_z_oknem_kontekstu():
    """Okno z context_length albo meta.n_ctx; po wyłączeniu serwera lista jest pusta."""
    class Modele(http.server.BaseHTTPRequestHandler):
        def do_GET(self):
            if self.path != "/v1/models":
                self.send_error(404)
                return
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.end_headers()
            self.wfile.write(json.dumps(LISTA).encode())

    with http.server.ThreadingHTTPServer(("127.0.0.1", 0), Modele) as serwer:
        adres = f"http://127.0.0.1:{serwer.server_port}/v1"
        watek = threading.Thread(target=serwer.serve_forever, args=(0.05,))
        watek.start()
        try:
            assert local_ai.modele(adres) == {"qwen3.8-27b": {"context_length": 262144},
                                              "inkling-2-mini": {"context_length": 696969}, "bez-okna": {}}
        finally:
            serwer.shutdown()
            watek.join()
    assert local_ai.modele(adres) == {}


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


def test_local_ai_stoi_na_liscie_zapasowych_gdy_glowny_dostawca_nie_jest_zalogowany(tmp_path, monkeypatch):
    """9.12 na Macu właściciela: główny ChatGPT bez logowania, w rozmowie wybrany model lokalny, a każda tura kończyła
    się „No Codex credentials stored”, bo Hermes sprawdza głównego dostawcę przed każdą turą. Włączony Local AI dopisuje
    się na koniec `fallback_providers` każdego profilu (lista zestawu modeli zostaje), także gdy serwer akurat nie
    odpowiada (nazwa modelu z polecenia zainstalowanego serwera); wyłączony znika z listy."""
    import sys
    from conftest import REPO
    sys.path.insert(0, str(REPO / "scripts"))
    import install_fleet
    u = _uklad(tmp_path)
    monkeypatch.setattr(local_ai, "modele", lambda adres, czas=3.0, klucz="": {})          # serwer nie odpowiada
    (u.stan / local_ai.PLIK).write_text(json.dumps({"wlaczony": True, "nazwa": "Local AI", "adres": local_ai.ADRES}))
    assert flota.ustawienia_profili(u, ["jarvo"])["wszystkie"]["fallback_providers-"] == ["local-ai"]   # model nieznany
    (u.stan / "llama-server.json").write_text(json.dumps({"argv": ["llama-server", "-m", "m.gguf", "--alias", "MiniCPM5", "-c", "65536"]}))
    klucze = flota.ustawienia_profili(u, ["jarvo"])["wszystkie"]
    assert klucze["fallback_providers+"] == [{"provider": "local-ai", "model": "MiniCPM5"}]
    cfg = {"model": {"provider": "openai-codex", "default": "gpt-5.5"},
           "fallback_providers": [{"provider": "openrouter", "model": "deepseek/deepseek-v4.1-flash"},
                                  {"provider": "local-ai", "model": "stary-model"}]}
    assert install_fleet.ustaw_klucze(cfg, klucze) is True
    assert cfg["fallback_providers"] == [{"provider": "openrouter", "model": "deepseek/deepseek-v4.1-flash"},
                                         {"provider": "local-ai", "model": "MiniCPM5"}]
    assert cfg["model"] == {"provider": "openai-codex", "default": "gpt-5.5"}              # wybór właściciela zostaje
    assert install_fleet.ustaw_klucze(cfg, klucze) is False                                # drugi raz: bez zmian
    monkeypatch.setattr(local_ai, "modele", lambda adres, czas=3.0, klucz="": {"qwen3.8-27b": {"context_length": 262144}})
    assert local_ai.zapasowy(u, local_ai.ustawienie(u), {"qwen3.8-27b": {}}) == {
        "fallback_providers+": [{"provider": "local-ai", "model": "qwen3.8-27b"}]}
    (u.stan / local_ai.PLIK).write_text(json.dumps({"wlaczony": False}))
    assert install_fleet.ustaw_klucze(cfg, flota.ustawienia_profili(u, ["jarvo"])["wszystkie"]) is True
    assert cfg["fallback_providers"] == [{"provider": "openrouter", "model": "deepseek/deepseek-v4.1-flash"}]
    pusty = {}
    assert install_fleet.ustaw_klucze(pusty, {"fallback_providers-": ["local-ai"]}) is False and pusty == {}


def test_local_ai_domyslny_zapisuje_sie_w_profilach_i_przetrwa_update(tmp_path, monkeypatch):
    """Zadanie A2: `wlacz(..., domyslny=True)` zapisuje `domyslny: true` w `<stan>/local-ai.json`, ustawia
    `model.provider=local-ai` i `model.default` we wszystkich profilach oraz zachowuje ten wybór w `klucze(u)`
    przy `jarvo update`, a `off` zdejmuje `domyslny`."""
    import types
    u = _uklad(tmp_path)
    (u.dane / "profiles" / "jarvo").mkdir(parents=True, exist_ok=True)
    (u.dane / "profiles" / "jarvo" / "config.yaml").write_text("model:\n  provider: openai-codex\n  default: gpt-6-luna\n", encoding="utf-8")
    zapisane = {}
    monkeypatch.setattr(telefon, "ustaw_w_profilach", lambda _u, m: zapisane.update(m) or list(m))
    monkeypatch.setattr(telefon, "restart_bramy_gdy_wolno", lambda _u: ("bez_zmian", ""))
    monkeypatch.setattr(telefon, "restart_gdy_wolno", lambda _u, _c: 0)
    monkeypatch.setattr(local_ai, "modele", lambda adres, czas=3.0, klucz="": {"qwen3-4b": {"context_length": 65536}})

    local_ai.wlacz(u, "http://127.0.0.1:8080/v1", nazwa="Qwen3 4B", lista={"qwen3-4b": {"context_length": 65536}}, domyslny=True)
    assert zapisane["jarvo"]["model.provider"] == "local-ai"
    assert zapisane["jarvo"]["model.default"] == "qwen3-4b"
    assert local_ai.ustawienie(u).get("domyslny") is True

    kl = local_ai.klucze(u)
    assert kl["model.provider"] == "local-ai" and kl["model.default"] == "qwen3-4b"

    local_ai.polecenie_off(u, types.SimpleNamespace(), [], {})
    assert local_ai.ustawienie(u).get("domyslny") is False
    assert "model.provider" not in local_ai.klucze(u)
