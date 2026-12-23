"""Rutyna z rozmowy (zgody/plugin/przypomnienia.py): narzędzia rozmowy, wynik w rozmowie, ostrzeżenie o brakach, pulpit
tylko z terminalem. Obieg zakładania idzie prawdziwym kodem Hermesa w osobnym procesie, gdy są JARVO_TEST_HERMES_SRC
i JARVO_HERMES_PYTHON; reszta działa bez Hermesa."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import types
from pathlib import Path

import pytest

import test_zgody as tz

REPO = Path(__file__).resolve().parents[1]
p = tz.z._przypomnienia
sr = tz.sr

HERMES_SRC = os.environ.get("JARVO_TEST_HERMES_SRC")
HERMES_PYTHON = os.environ.get("JARVO_HERMES_PYTHON")

CFG = {"rozmowa": {"terminal", "komputer", "file", "phone", "cronjob"}, "cron": {"file", "phone"}}


@pytest.fixture
def hermes(monkeypatch):
    """Atrapa tych funkcji Hermesa, których używa moduł; zadania w słowniku zamiast w jobs.json."""
    zadania: dict = {}

    def modul(nazwa, **pola):
        m = types.ModuleType(nazwa)
        m.__dict__.update(pola)
        monkeypatch.setitem(sys.modules, nazwa, m)
        rodzic, _, dziecko = nazwa.rpartition(".")
        if rodzic:
            if rodzic not in sys.modules:
                modul(rodzic, __path__=[])
            monkeypatch.setattr(sys.modules[rodzic], dziecko, m, raising=False)

    narzedzia = {"web_search": "web", "browser_exec": "browser", "read_file": "file"}
    modul("tools.registry", registry=types.SimpleNamespace(
        get_all_tool_names=lambda: list(narzedzia), get_toolset_for_tool=narzedzia.get))
    modul("tools.toolsets", enabled_mcp_server_names=lambda cfg: {"phone"},
          _get_platform_tools=lambda cfg, platforma: set(cfg["cron" if platforma == "cron" else "rozmowa"]))
    modul("cron.scheduler", _resolve_cron_disabled_toolsets=lambda cfg: ["cronjob", "clarify"],
          _resolve_cron_enabled_toolsets=lambda z, cfg: [*(z.get("enabled_toolsets") or cfg["cron"]), "phone"])
    modul("cron.jobs", get_job=zadania.get, update_job=lambda jid, zmiany: zadania[jid].update(zmiany))
    modul("gateway.session_context", get_session_env=lambda nazwa, domyslne="": "api_server")
    monkeypatch.setattr(p, "_konfiguracja", lambda: CFG)
    return zadania


def wywolaj(zadania, **args):
    """Middleware z narzędziem, które zapisuje zadanie jak `cronjob_manage`."""
    def narzedzie(a):
        jid = a.get("job_id") or "abcdef012345"
        zadania.setdefault(jid, {}).update({k: v for k, v in a.items() if v is not None and k != "action"})
        return json.dumps({"success": True, "job_id": jid})
    wynik = p.rutyna_z_rozmowy("cronjob_manage", args, narzedzie, session_id="jarvo_w_1_jarvo")
    return json.loads(wynik)


def test_przypomnienie_z_rozmowy_ma_jej_narzedzia_i_oddaje_wynik_w_niej(hermes):
    """23.12: przypomnienie bez terminala, z celem `all`, który nie miał dokąd oddać wyniku."""
    w = wywolaj(hermes, action="create", schedule="in 1h", deliver="all", enabled_toolsets=["file"],
                prompt="Sprawdź w terminalu odpowiedź na telefonie.")
    z = hermes["abcdef012345"]
    assert z["enabled_toolsets"] == ["file", "komputer", "terminal"]
    assert z["deliver"] == "local" and z["catch_up"] is True
    assert z["origin"] == {"platform": "api_server", "chat_id": "jarvo_w_1_jarvo"}
    assert "uwaga" not in w


def test_zmiana_naprawia_rutyne_z_rozmowy_a_rutyna_z_repo_zostaje_przy_swojej_liscie(hermes):
    hermes["abcdef012345"] = {"enabled_toolsets": ["file"], "prompt": "x"}
    hermes["jarvo-patrol"] = {"enabled_toolsets": ["file"], "prompt": "x"}
    wywolaj(hermes, action="update", job_id="abcdef012345", prompt="Uruchom terminal.")
    wywolaj(hermes, action="update", job_id="jarvo-patrol", schedule="every 1h")
    assert hermes["abcdef012345"]["enabled_toolsets"] == ["file", "komputer", "terminal"]
    assert hermes["jarvo-patrol"]["enabled_toolsets"] == ["file"]


@pytest.mark.parametrize("polecenie,brak", [
    ("Otwórz GIMP na pulpicie i sprawdź.", "pulpitu"),
    ("Sprawdź pocztę i ustaw kolejne przypomnienie.", "zakładania rutyn"),
    ("Otwórz stronę przez browser_exec.", "browser_exec"),
])
def test_brak_narzedzia_wychodzi_przy_zakladaniu(hermes, polecenie, brak):
    w = wywolaj(hermes, action="create", schedule="in 1h", prompt=polecenie)
    assert brak in w["uwaga"] and "job_id=abcdef012345" in w["uwaga"]


def prosba(*nazwy):
    return {"body": {"tools": [{"type": "function", "function": {"name": n}} for n in nazwy]}}


def test_pulpit_bez_terminala_tylko_oglada(sr):
    """Makro LibreOffice, konsola GIMP-a i menedżer plików uruchamiają polecenia systemu tak samo jak terminal."""
    p.zapamietaj_narzedzia(session_id="s1", request=prosba("pulpit", "read_file"))
    for args in ({"akcja": "uruchom", "program": "writer"}, {"akcja": "klawisz", "klawisz": "alt+F11"},
                 {"akcja": "kroki", "kroki": [{"akcja": "klawisz", "klawisz": "F5"}]}):
        w = tz.hak("pulpit", **args)
        assert tz.akcja(w) == "block" and "nie ma terminala" in w["message"] and "jedno zdanie" in w["message"]
    assert tz.hak("pulpit", akcja="zobacz") is None and tz.hak("pulpit", akcja="okna") is None
    p.zapamietaj_narzedzia(session_id="s1", request=prosba("pulpit", "terminal"))
    assert tz.hak("pulpit", akcja="uruchom", program="writer") is None


def test_brak_narzedzia_w_rutynie_konczy_sie_jednym_zdaniem():
    gdzie = {"kto": "cron"}
    f = p.owin_brak(lambda nazwa, znane: f"Tool '{nazwa}' does not exist.", lambda: gdzie["kto"])
    assert p.JEDNO_ZDANIE in f("terminal", [])
    gdzie["kto"] = None
    assert p.JEDNO_ZDANIE not in f("terminal", [])
    assert p.owin_brak(f, lambda: None) is f


@pytest.mark.skipif(not (HERMES_SRC and HERMES_PYTHON), reason="ustaw JARVO_TEST_HERMES_SRC i JARVO_HERMES_PYTHON")
def test_zakladanie_na_prawdziwym_hermesie(tmp_path):
    """Prawdziwe `cronjob_manage` i prawdziwy wybór narzędzi rutyny: zapisane zadanie dostaje terminal i rozmowę."""
    (tmp_path / "config.yaml").write_text(
        "platform_toolsets:\n  api_server: [file, terminal, cronjob]\n  cron: [file]\n", encoding="utf-8")
    kod = f"""
import importlib.util, json, sys
sys.path[:0] = [{HERMES_SRC!r}, {str(REPO)!r}]
spec = importlib.util.spec_from_file_location("p", {str(REPO / "zgody/plugin/przypomnienia.py")!r})
p = importlib.util.module_from_spec(spec); spec.loader.exec_module(p)
from gateway.session_context import set_session_vars
set_session_vars(platform="api_server", chat_id="jarvo_w_1_jarvo")
import tools.cronjob_tools as ct
from cron.jobs import get_job
from cron.scheduler import _resolve_cron_enabled_toolsets
from agent import conversation_loop as petla
def zaloz(**a):
    return json.loads(p.rutyna_z_rozmowy("cronjob_manage", {{"action": "create", "schedule": "in 1h", **a}},
                                         ct._cronjob_handler, session_id="jarvo_w_1_jarvo"))
w = zaloz(name="DM", prompt="Sprawdź w terminalu.", deliver="all")
z = get_job(w["job_id"])
b = zaloz(name="GIMP", prompt="Otwórz GIMP na pulpicie.")
print(json.dumps({{"cel": z["deliver"], "origin": z["origin"], "nadrobi": z["catch_up"], "uwaga": w.get("uwaga"),
    "narzedzia": _resolve_cron_enabled_toolsets(z, p._konfiguracja()), "pulpit": b.get("uwaga"),
    "petla": callable(petla._invalid_tool_name_error_content)}}))
"""
    env = {**os.environ, "HERMES_HOME": str(tmp_path), "PYTHONDONTWRITEBYTECODE": "1"}
    r = subprocess.run([HERMES_PYTHON, "-c", kod], env=env, cwd=tmp_path, capture_output=True, text=True, timeout=180)
    assert r.returncode == 0, r.stderr[-3000:]
    w = json.loads(r.stdout.strip().splitlines()[-1])
    assert w["cel"] == "local" and w["nadrobi"] is True and w["uwaga"] is None and w["petla"]
    assert w["origin"] == {"platform": "api_server", "chat_id": "jarvo_w_1_jarvo"}
    assert {"terminal", "file"} <= set(w["narzedzia"]) and "cronjob" not in w["narzedzia"]
    assert "pulpitu" in w["pulpit"]
