"""Config profilu po wdrożeniu (scripts/profile_model.py): wybór właściciela przetrwa, nietknięty model idzie za flotą."""

import json
import subprocess
import sys
import threading
import time
from pathlib import Path

import pytest
import yaml

SCRIPT = Path(__file__).resolve().parents[1] / "scripts" / "profile_model.py"
sys.path.insert(0, str(SCRIPT.parent))
import fleetlib as fl  # noqa: E402
import profile_model as pm  # noqa: E402


@pytest.fixture
def prof(tmp_path):
    (tmp_path / "prof").mkdir()
    return tmp_path / "prof"


def cfg(p, provider, model, **reszta):
    (p / "config.yaml").write_text(yaml.safe_dump({"model": {"provider": provider, "default": model, **reszta}, "x": 1}),
                                   encoding="utf-8")


def czytaj(p):
    return yaml.safe_load((p / "config.yaml").read_text(encoding="utf-8"))


def model(p):
    return czytaj(p)["model"]


def update(prof, fleet_provider, fleet_model, **reszta):
    """Wdrożenie: config z budowy obok profilu, potem skrypt, jak po `hermes profile update`."""
    zrodlo = prof.parent / "budowa.yaml"
    zrodlo.write_text(yaml.safe_dump({"model": {"provider": fleet_provider, "default": fleet_model}, "x": 2, **reszta}),
                      encoding="utf-8")
    r = subprocess.run([sys.executable, str(SCRIPT), str(zrodlo), str(prof)], capture_output=True, text=True,
                       encoding="utf-8")
    assert r.returncode == 0, r.stderr
    return r.stdout


def test_fleet_change_applies_when_untouched(prof):
    update(prof, "openrouter", "a")                                        # pierwsza instalacja
    update(prof, "commandcode", "deepseek/deepseek-v4-pro")
    assert czytaj(prof) == {"model": {"provider": "commandcode", "default": "deepseek/deepseek-v4-pro"}, "x": 2}


def test_panel_choice_survives_update(prof):
    update(prof, "commandcode", "deepseek/deepseek-v4-pro")
    cfg(prof, "commandcode", "zai-org/GLM-5.1")                            # zmiana w panelu
    for _ in range(2):                                                     # kolejne aktualizacje też
        update(prof, "commandcode", "deepseek/deepseek-v4-pro")
        assert model(prof) == {"provider": "commandcode", "default": "zai-org/GLM-5.1"} and czytaj(prof)["x"] == 2


def test_wlasny_dostawca_z_adresem_i_kluczem_przetrwa(prof):
    """Adres własnego dostawcy (`base_url`) ginął przy aktualizacji i Jarvo pytał o model zły serwer."""
    update(prof, "openrouter", "a")
    wlasny = {"base_url": "https://moj.example/v1", "api_key": "klucz-testowy", "api_mode": "chat_completions"}
    cfg(prof, "custom", "moj-model", **wlasny)
    update(prof, "openrouter", "b")
    assert model(prof) == {"provider": "custom", "default": "moj-model", **wlasny}
    # sam adres dopisany do modelu floty (pośrednik) to też wybór właściciela
    cfg(prof, "openrouter", "b", base_url="https://posrednik.example/v1")
    update(prof, "openrouter", "c")
    assert model(prof) == {"provider": "openrouter", "default": "b", "base_url": "https://posrednik.example/v1"}


@pytest.mark.parametrize('znacznik', [None, '{'])
def test_powrot_z_wlasnym_serwerem_nawet_bez_znacznika(prof, znacznik):
    if znacznik is not None:
        (prof / pm.MARK).write_text(znacznik, encoding='utf-8')
    cfg(prof, 'custom', 'model-wlasciciela', base_url='https://owner.example/v1')
    for domyslny in ('alpha', 'beta'):
        update(prof, 'openrouter', domyslny)
        assert model(prof) == {'default': 'model-wlasciciela', 'provider': 'custom', 'base_url': 'https://owner.example/v1'}
        assert json.loads((prof / pm.MARK).read_text())['default'] == domyslny


def test_panel_choice_recalibrates_soul(prof):
    """Model zmieniony w panelu dostaje w SOUL kalibrację swojej rodziny (ta sama rola)."""
    soul = f"# Web\n\nprotokół\n\n{fl.calibration_section('gpt-6-luna', False)}\n\n## Język\n"
    update(prof, "openai-codex", "gpt-6-luna")
    cfg(prof, "openrouter", "anthropic/claude-sonnet-5")                   # zmiana w panelu
    (prof / "SOUL.md").write_text(soul, encoding="utf-8")                  # SOUL z buildu (pod GPT)
    update(prof, "openai-codex", "gpt-6-luna")
    new = (prof / "SOUL.md").read_text(encoding="utf-8")
    assert "(anthropic/claude-sonnet-5)" in new and "gpt-6-luna" not in new
    assert "<!-- Jarvo:CALIBRATION wykonawca -->" in new and new.endswith("## Język\n")


def test_zgody_wlasciciela_zostaja_a_z_budowy_nie_wchodza(prof):
    update(prof, "p", "m")
    d = czytaj(prof)
    d.update(command_allowlist=["moje polecenie"], hooks_auto_accept=False,
             plugins={"entries": {"w": {"granted_capabilities": ["siec"], "allow_stare": True,
                                        "llm": {"allow_model_override": True}}}})
    (prof / "config.yaml").write_text(yaml.safe_dump(d), encoding="utf-8")
    update(prof, "p", "m", command_allowlist=["obce"], hooks_auto_accept=True, HERMES_ACCEPT_HOOKS="1",
           plugins={"enabled": ["w"], "entries": {"w": {"ustawienie": 5, "llm": {"model": "x"}},
                                                  "obca": {"granted_capabilities": ["wszystko"], "allow_x": True}}})
    po = czytaj(prof)
    assert po["command_allowlist"] == ["moje polecenie"] and po["hooks_auto_accept"] is False
    assert "HERMES_ACCEPT_HOOKS" not in po and po["plugins"]["enabled"] == ["w"]
    assert po["plugins"]["entries"]["w"] == {"granted_capabilities": ["siec"], "allow_stare": True, "ustawienie": 5,
                                             "llm": {"allow_model_override": True, "model": "x"}}
    assert po["plugins"]["entries"]["obca"] == {}


def test_teksty_wielowierszowe_i_kratka_bez_zmian(prof, tmp_path):
    """Napis z pustymi liniami i `#` w środku długiego napisu wracają co do znaku, a drugi przebieg niczego nie zmienia."""
    tekst = "pierwsza linia\n\n\n  wcięta # to nie komentarz\n\nostatnia bez końca"
    dlugi = "słowo " * 60 + "# w środku długiego napisu " + "słowo " * 60 + "koniec"
    zrodlo = tmp_path / "budowa.yaml"
    zrodlo.write_text(yaml.safe_dump({"model": {"provider": "p", "default": "m"}, "agent": {"a": tekst, "b": dlugi,
                                      "c": "  \n#\n\n", "d": "x\n\n"}}, allow_unicode=True), encoding="utf-8")
    pm.config_profilu(zrodlo, prof)
    pierwszy = (prof / "config.yaml").read_bytes()
    assert czytaj(prof)["agent"] == {"a": tekst, "b": dlugi, "c": "  \n#\n\n", "d": "x\n\n"}
    d = czytaj(prof)
    d["model"] = {"provider": "custom", "default": "m2", "base_url": "https://x/#v1", "opis": tekst}
    (prof / "config.yaml").write_text(yaml.safe_dump(d), encoding="utf-8")
    pm.config_profilu(zrodlo, prof)
    drugi = (prof / "config.yaml").read_bytes()
    pm.config_profilu(zrodlo, prof)
    assert drugi != pierwszy and (prof / "config.yaml").read_bytes() == drugi
    assert model(prof)["opis"] == tekst and czytaj(prof)["agent"]["b"] == dlugi


def test_mozg_podlaczony_w_trakcie_wdrozenia_zostaje(prof, tmp_path):
    """Panel trzyma zamek configu i zapisuje wybór; wdrożenie czeka, czyta świeży config i zostawia wybór."""
    update(prof, "openrouter", "a")
    (tmp_path / "budowa.yaml").write_text(yaml.safe_dump({"model": {"provider": "openrouter", "default": "b"}}),
                                          encoding="utf-8")
    with fl.zamek_configu(prof / "config.yaml"):
        w = threading.Thread(target=pm.config_profilu, args=(tmp_path / "budowa.yaml", prof))
        w.start()
        time.sleep(0.3)
        assert w.is_alive() and model(prof)["default"] == "a", "wdrożenie ma czekać na zapis panelu"
        cfg(prof, "openai-codex", "gpt-6-luna")
    w.join(10)
    assert not w.is_alive() and model(prof) == {"provider": "openai-codex", "default": "gpt-6-luna"}
    assert json.loads((prof / pm.MARK).read_text(encoding="utf-8")) == {"provider": "openrouter", "default": "b"}


def test_klucze_instalacji_w_tym_samym_zapisie(prof, tmp_path, monkeypatch):
    """Brama nie zobaczy configu z budowy bez kluczy tej instalacji (serwer MCP telefonu, model lokalny)."""
    zrodlo = tmp_path / "budowa.yaml"
    zrodlo.write_text("model: {provider: p, default: m}\n", encoding="utf-8")
    zapisy, dump = [], pm.dump
    monkeypatch.setattr(pm, "dump", lambda d, cel: (zapisy.append(dict(d)), dump(d, cel)))
    pm.config_profilu(zrodlo, prof, {"a.b": 1}, lambda d, k: d.update(a={"b": k["a.b"]}))
    assert [z["a"] for z in zapisy] == [{"b": 1}] and czytaj(prof)["a"] == {"b": 1}
