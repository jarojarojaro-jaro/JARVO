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
