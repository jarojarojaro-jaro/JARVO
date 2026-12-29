"""Rutyna z rozmowy (zgody/plugin/przypomnienia.py): narzędzia rozmowy, wynik w rozmowie, ostrzeżenie o brakach, pulpit
tylko z terminalem. Zakładanie i jeden prawdziwy przebieg harmonogramu idą kodem Hermesa w osobnym procesie, gdy są
JARVO_TEST_HERMES_SRC i JARVO_HERMES_PYTHON; reszta działa bez Hermesa."""
from __future__ import annotations

import json
import os
import subprocess
import sys
import threading
import types
from pathlib import Path

import pytest

import test_zgody as tz
from conftest import load_script

REPO = Path(__file__).resolve().parents[1]
p = tz.z._przypomnienia
sr = tz.sr
ID = "abcdef012345"

HERMES_SRC = os.environ.get("JARVO_TEST_HERMES_SRC")
HERMES_PYTHON = os.environ.get("JARVO_HERMES_PYTHON")
hermes_prawdziwy = pytest.mark.skipif(not (HERMES_SRC and HERMES_PYTHON),
                                      reason="ustaw JARVO_TEST_HERMES_SRC i JARVO_HERMES_PYTHON")


@pytest.fixture
def hermes(monkeypatch):
    """Atrapa tych funkcji Hermesa, których używa moduł; zadania w słowniku zamiast w jobs.json."""
    h = types.SimpleNamespace(zadania={}, platforma="api_server", mcp={"phone"}, zestawy={
        "api_server": {"terminal", "komputer", "file", "phone", "cronjob"},
        "telegram": {"terminal", "file", "phone"}, "cron": {"file", "phone"}})

    def modul(nazwa, **pola):
        m = types.ModuleType(nazwa)
        m.__dict__.update(pola)
        monkeypatch.setitem(sys.modules, nazwa, m)
        rodzic, _, dziecko = nazwa.rpartition(".")
        if rodzic:
            if rodzic not in sys.modules:
                modul(rodzic, __path__=[])
            monkeypatch.setattr(sys.modules[rodzic], dziecko, m, raising=False)

    def wlaczone(z, cfg):
        lista = z.get("enabled_toolsets")
        if lista is None:
            return sorted(h.zestawy["cron"])
        if not lista or "no_mcp" in lista or set(lista) & h.mcp:
            return [t for t in lista if t != "no_mcp"]
        return [*lista, *h.mcp]

    narzedzia = {"web_search": "web", "browser_exec": "browser", "read_file": "file", "phone_tap": "mcp-phone"}
    modul("tools.registry", registry=types.SimpleNamespace(
        get_all_tool_names=lambda: list(narzedzia), get_toolset_for_tool=narzedzia.get))
    modul("tools.toolsets", enabled_mcp_server_names=lambda cfg: h.mcp,
          _get_platform_tools=lambda cfg, platforma: set(h.zestawy[platforma]))
    modul("cron.scheduler", _resolve_cron_disabled_toolsets=lambda cfg: ["cronjob", "clarify"],
          _resolve_cron_enabled_toolsets=wlaczone)
    modul("cron.jobs", get_job=h.zadania.get, update_job=lambda jid, zmiany: h.zadania[jid].update(zmiany))
    modul("gateway.session_context", get_session_env=lambda nazwa, domyslne="": h.platforma)
    monkeypatch.setattr(p, "_konfiguracja", dict)
    return h


def wywolaj(h, **args):
    """Middleware z narzędziem, które zapisuje zadanie jak `cronjob_manage` (update oddaje id tylko w `job`)."""
    def narzedzie(a):
        jid = a.get("job_id") or ID
        z = h.zadania.setdefault(jid, {})
        z.update({k: v for k, v in a.items() if v is not None and k not in ("action", "schedule")})
        if a.get("schedule"):
            z["schedule"] = {"kind": "once" if a["schedule"].startswith("in ") else "interval"}
        return json.dumps({"success": True, "job": {"job_id": jid},
                           **({"job_id": jid} if a["action"] == "create" else {})})
    return json.loads(p.rutyna_z_rozmowy("cronjob_manage", args, narzedzie, session_id="s-1"))


def test_przypomnienie_z_rozmowy_ma_jej_narzedzia_i_oddaje_wynik_w_niej(hermes):
    """23.12: przypomnienie bez terminala, z celem `all`, który nie miał dokąd oddać wyniku."""
    w = wywolaj(hermes, action=" Create ", schedule="in 1h", deliver="all", enabled_toolsets=["file"],
                prompt="Sprawdź w terminalu odpowiedź na telefonie.")
    z = hermes.zadania[ID]
    assert z["enabled_toolsets"] == ["file", "komputer", "terminal"]
    assert z["deliver"] == "local" and z["catch_up"] is True
    assert z["origin"] == {"platform": "api_server", "chat_id": "s-1"}
    assert "uwaga" not in w and "także gdy nic nowego" in w["wynik"]
    assert "milczy" in wywolaj(hermes, action="create", schedule="1h", prompt="x")["wynik"]


@pytest.mark.parametrize("rozmowa,cron,mcp,lista", [
    ({"file", "phone"}, {"file", "phone"}, {"phone"}, None),                 # te same: domyślna lista rutyn
    ({"file", "phone"}, {"file", "terminal", "phone"}, {"phone"}, ["file"]),   # rutyna nie dostaje więcej niż rozmowa
    ({"file", "phone"}, {"web"}, {"phone", "biuro"}, ["file", "phone"]),     # tylko część serwerów MCP
    ({"file"}, {"web"}, {"phone"}, ["file", "no_mcp"]),
    ({"phone"}, {"web"}, {"phone"}, ["phone"]),                              # pusta lista odebrałaby też MCP
    (set(), {"web"}, {"phone"}, []),
])
def test_narzedzia_rutyny_sa_dokladnie_te_co_w_rozmowie(hermes, rozmowa, cron, mcp, lista):
    hermes.zestawy.update(api_server=rozmowa, cron=cron)
    hermes.mcp = mcp
    assert p.narzedzia_rozmowy({}, "api_server") == lista


def test_zmiana_naprawia_rutyne_z_rozmowy_a_rutyna_z_repo_zostaje_przy_swojej_liscie(hermes):
    inna = {"platform": "api_server", "chat_id": "s-inna"}
    hermes.zadania.update({ID: {"enabled_toolsets": ["file"], "prompt": "x"},
                           "0123456789ab": {"enabled_toolsets": ["file"], "prompt": "x", "origin": inna},
                           "jarvo-patrol": {"enabled_toolsets": ["file"], "prompt": "x"}})
    for jid in list(hermes.zadania):
        wywolaj(hermes, action="update", job_id=jid, prompt="Uruchom terminal.")
    assert hermes.zadania[ID]["enabled_toolsets"] == ["file", "komputer", "terminal"]
    assert hermes.zadania[ID]["origin"]["chat_id"] == "s-1"                      # stare bez rozmowy dostaje tę
    assert hermes.zadania["0123456789ab"]["origin"] == inna                      # wynik dalej w rozmowie, w której powstało
    assert hermes.zadania["jarvo-patrol"]["enabled_toolsets"] == ["file"]
    assert "origin" not in hermes.zadania["jarvo-patrol"] and "deliver" not in hermes.zadania[ID]
    hermes.zestawy["api_server"] = {"file", "phone"}                             # jak domyślna: lista i tak wpisana
    wywolaj(hermes, action="update", job_id=ID, prompt="x")
    assert hermes.zadania[ID]["enabled_toolsets"] == ["file", "phone"]


def test_rozmowa_w_kanale_z_wysylka_dostaje_wynik_w_nim(hermes):
    hermes.platforma = "telegram"
    w = wywolaj(hermes, action="create", schedule="in 1h", deliver="all", prompt="x")
    assert hermes.zadania[ID]["deliver"] == "origin" and "origin" not in hermes.zadania[ID] and "wynik" not in w


def test_inne_wywolania_i_nieudane_zakladanie_bez_zmian(hermes):
    widziane = []
    p.rutyna_z_rozmowy("cronjob_manage", {"action": "list"}, widziane.append)
    p.rutyna_z_rozmowy("terminal", {"action": "create"}, widziane.append)
    assert widziane == [{"action": "list"}, {"action": "create"}]
    zle = json.dumps({"success": False, "error": "zły termin"})
    assert p.rutyna_z_rozmowy("cronjob_manage", {"action": "create"}, lambda a: zle, session_id="s-1") == zle


@pytest.mark.parametrize("polecenie,brak", [
    ("Otwórz GIMP na pulpicie i sprawdź.", "pulpitu"), ("Open GIMP on the desktop.", "pulpitu"),
    ("Sprawdź pocztę i ustaw kolejne przypomnienie.", "zakładania rutyn"),
    ("Check mail and set another reminder.", "zakładania rutyn"),
    ("Otwórz stronę przez browser_exec.", "`browser_exec`"),
])
def test_brak_narzedzia_wychodzi_przy_zakladaniu(hermes, polecenie, brak):
    w = wywolaj(hermes, action="create", schedule="in 1h", prompt=polecenie)
    assert brak in w["uwaga"] and f"job_id={ID}" in w["uwaga"]


def test_narzedzia_serwera_mcp_nie_sa_brakiem(hermes):
    assert "uwaga" not in wywolaj(hermes, action="create", schedule="in 1h", prompt="Dotknij phone_tap na telefonie.")


def prosba(*nazwy):
    return {"body": {"tools": [{"type": "function", "function": {"name": n}} for n in nazwy]}}


def test_pulpit_bez_terminala_tylko_oglada(sr):
    """Makro LibreOffice, konsola GIMP-a i menedżer plików uruchamiają polecenia systemu tak samo jak terminal."""
    p.zapamietaj_narzedzia(session_id="s1", request=prosba("pulpit", "read_file"))

    def hak(**args):
        return tz.z.straznik_zgod(tool_name="pulpit", args=args, session_id="s1")
    for args in ({"akcja": "uruchom", "program": "writer"}, {"akcja": "klawisz", "klawisz": "alt+F11"},
                 {"akcja": "kroki", "kroki": [{"akcja": "zobacz"}, {"akcja": "klawisz", "klawisz": "F5"}]}):
        w = hak(**args)
        assert tz.akcja(w) == "block" and "nie ma terminala" in w["message"] and "jedno zdanie" in w["message"]
    assert hak(akcja="zobacz") is None and hak(akcja="kroki", kroki=[{"akcja": "okna"}, {"akcja": "czekaj"}]) is None
    p.zapamietaj_narzedzia(session_id="s1", request=prosba("pulpit", "terminal"))
    assert hak(akcja="uruchom", program="writer") is None


def test_brak_narzedzia_w_rutynie_konczy_sie_jednym_zdaniem():
    gdzie = {"kto": "cron"}
    f = p.owin_brak(lambda nazwa, znane: f"Tool '{nazwa}' does not exist.", lambda: gdzie["kto"])
    assert p.JEDNO_ZDANIE in f("terminal", [])
    gdzie["kto"] = None
    assert p.JEDNO_ZDANIE not in f("terminal", [])
    assert p.owin_brak(f, lambda: None) is f


def test_to_samo_przypomnienie_drugi_raz_i_sprawdz_bez_ogonkow(sr, monkeypatch):
    """Wykonane przypomnienie stoi w jobs.json jeszcze kilka dni; nie może blokować następnego o tej samej nazwie."""
    tz.ustaw_tryb(monkeypatch, "auto")
    (sr.home / "cron").mkdir()
    plik = sr.home / "cron" / "jobs.json"

    def zaloz(nazwa, schedule="in 1h"):
        return tz.hak("cronjob_manage", action="create", name=nazwa, schedule=schedule, prompt="x")
    plik.write_text(json.dumps({"jobs": [{"id": ID, "name": "Lek", "enabled": False, "state": "completed"}]}))
    assert zaloz("Lek") is None and zaloz("sprawdz-dm") is None and zaloz("sprawdz-dm", "2027-01-02T09:00") is None
    assert tz.akcja(zaloz("sprawdz-dm", "every 1h")) == "block" and tz.akcja(zaloz("test")) == "block"
    plik.write_text(json.dumps({"jobs": [{"id": ID, "name": "Lek", "enabled": True, "state": "scheduled"}]}))
    assert tz.akcja(zaloz("lek")) == "block"


@hermes_prawdziwy
def test_zalozenie_i_jeden_przebieg_na_prawdziwym_hermesie(tmp_path):
    """Prawdziwe `cronjob_manage`, zegar harmonogramu i agent z atrapą modelu: zadanie ma terminal rozmowy, używa go,
    zapisuje odpowiedź, a kolejne takty (nowe procesy) nie uruchamiają go drugi raz."""
    am = load_script("scripts/atrapa_modelu.py", "jarvo_test_zprz_atrapa")
    serwer = am.Serwer(("127.0.0.1", 0), am.Obsluga)
    threading.Thread(target=serwer.serve_forever, daemon=True).start()
    from test_przypomnienia import Swiat
    panel = Swiat(tmp_path)
    home = panel.profil
    panel.db.ustaw_sesje(panel.boczna, "jarvo", "s-1")
    (home / "config.yaml").write_text(
        "platform_toolsets:\n  api_server: [file, terminal, cronjob]\n  cron: [file]\n"
        f"model: {{provider: custom, base_url: 'http://127.0.0.1:{serwer.server_port}/v1', default: atrapa}}\n",
        encoding="utf-8")
    zaloz = f"""
import importlib.util, json, sys
sys.path[:0] = [{HERMES_SRC!r}]
spec = importlib.util.spec_from_file_location("p", {str(REPO / "zgody/plugin/przypomnienia.py")!r})
p = importlib.util.module_from_spec(spec); spec.loader.exec_module(p)
from gateway.session_context import set_session_vars
set_session_vars(platform="api_server", chat_id="s-1")
import tools.cronjob_tools as ct
from cron.jobs import get_job, update_job
from cron.scheduler import _resolve_cron_enabled_toolsets
from agent import conversation_loop as petla
def nowe(**a):
    return json.loads(p.rutyna_z_rozmowy("cronjob_manage", {{"action": "create", "schedule": "in 1m", **a}},
                                         ct._cronjob_handler, session_id="s-1"))
w = nowe(name="DM", prompt='Sprawdź. [narzedzie:terminal {{"command": "echo dziala-$((40+2))"}}]', deliver="all")
z = get_job(w["job_id"])
b = nowe(name="GIMP", prompt="Otwórz GIMP na pulpicie.", schedule="in 5h")
u = json.loads(p.rutyna_z_rozmowy("cronjob_manage", {{"action": "update", "job_id": b["job_id"], "prompt": "Zamknij."}},
                                  ct._cronjob_handler, session_id="s-1"))
print(json.dumps({{"id": w["job_id"], "z": z, "wynik": w.get("wynik"), "uwaga": w.get("uwaga"), "pulpit": b.get("uwaga"),
    "po_zmianie": u.get("uwaga"), "zmiana": u["success"],
    "narzedzia": _resolve_cron_enabled_toolsets(z, p._konfiguracja()),
    "petla": callable(petla._invalid_tool_name_error_content)}}))
"""
    takt = f"""
import sys
sys.path[:0] = [{HERMES_SRC!r}]
import cron.scheduler_tick as t
print("uruchomione", t.tick(verbose=False))
"""
    # takt sam wstaje bramę tego HERMES_HOME i oddaje jej przebieg; po teście ma nie zostać
    koniec = f"""
import os, signal, sys, time
from pathlib import Path
sys.path[:0] = [{HERMES_SRC!r}]
from gateway.status import live_gateway_pid_for_home
pid = live_gateway_pid_for_home(Path({str(home)!r}))
if pid:
    os.kill(pid, signal.SIGTERM)
for _ in range(100):
    if not live_gateway_pid_for_home(Path({str(home)!r})):
        break
    time.sleep(0.3)
else:
    os.kill(pid, 9)
print("koniec", pid)
"""
    env = {**{k: v for k, v in os.environ.items() if not k.startswith("HERMES_")}, "HERMES_HOME": str(home),
           "PYTHONDONTWRITEBYTECODE": "1", "OPENAI_API_KEY": "atrapa"}

    def uruchom(kod):
        r = subprocess.run([HERMES_PYTHON, "-c", kod], env=env, cwd=tmp_path, capture_output=True, text=True, timeout=240)
        assert r.returncode == 0, (r.stdout + r.stderr)[-4000:]
        return r.stdout.strip().splitlines()[-1]
    try:
        w = json.loads(uruchom(zaloz))
        z = w["z"]
        assert z["deliver"] == "local" and z["catch_up"] is True and w["uwaga"] is None and w["petla"]
        assert z["origin"] == {"platform": "api_server", "chat_id": "s-1"} and "tej rozmowy" in w["wynik"]
        assert {"terminal", "file"} <= set(w["narzedzia"]) and "cronjob" not in w["narzedzia"]
        assert "pulpitu" in w["pulpit"] and w["zmiana"] and w["po_zmianie"] is None
        jobs = home / "cron" / "jobs.json"
        dane = json.loads(jobs.read_text(encoding="utf-8"))          # termin minął godzinę temu: komputer był wyłączony
        for x in dane["jobs"]:
            if x["id"] == w["id"]:
                x["next_run_at"] = x["schedule"]["run_at"] = "2026-01-02T03:04:05+00:00"
        jobs.write_text(json.dumps(dane), encoding="utf-8")
        for _ in range(3):
            uruchom(takt)
        zapisy = list((home / "cron" / "output" / w["id"]).glob("*.md"))
        assert len(zapisy) == 1, zapisy
        odpowiedz = zapisy[0].read_text(encoding="utf-8").rpartition("## Response\n")[2]
        assert "dziala-42" in odpowiedz
        assert json.loads(jobs.read_text(encoding="utf-8"))["jobs"][0]["state"] == "completed"
        # Przerwanie między trwałym zapisem raportu a dostarczeniem go do wątku.
        panel.archiwum.zbierz()
        panel.restart()
        panel.runda()
        panel.restart()
        panel.runda()
        assert panel.teksty(panel.glowna) == []
        assert panel.teksty(panel.boczna) == [odpowiedz.strip()]
        assert panel.db.watek(panel.boczna)["nieprzeczytane"] == 1
    finally:
        panel.db.zamknij()
        uruchom(koniec)
        serwer.shutdown()
