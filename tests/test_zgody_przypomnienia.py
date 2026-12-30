"""Rutyna z rozmowy (zgody/plugin/przypomnienia.py): narzędzia rozmowy, wynik w rozmowie, ostrzeżenie o brakach, pulpit
tylko z terminalem. Zakładanie i jeden prawdziwy przebieg harmonogramu idą kodem Hermesa w osobnym procesie, gdy są
JARVO_TEST_HERMES_SRC i JARVO_HERMES_PYTHON; reszta działa bez Hermesa."""
from __future__ import annotations

import json
import os
import shutil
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

    narzedzia = {"web_search": "web", "browser_exec": "browser", "read_file": "file",
                 "mcp__phone__act": "mcp-phone", "mcp__biuro__wyslij_mail": "mcp-biuro", "s3_upload": "s3"}
    modul("tools.registry", registry=types.SimpleNamespace(
        get_all_tool_names=lambda: list(narzedzia), get_toolset_for_tool=narzedzia.get))
    modul("tools.toolsets", enabled_mcp_server_names=lambda cfg: h.mcp,
          _get_platform_tools=lambda cfg, platforma: set(h.zestawy[platforma]))
    modul("cron.scheduler", _resolve_cron_disabled_toolsets=lambda cfg: ["cronjob", "clarify"],
          _resolve_cron_enabled_toolsets=wlaczone)
    def znajdz(ref):
        jid = ref if ref in h.zadania else next((k for k, z in h.zadania.items() if z.get("name") == ref), None)
        return {**h.zadania[jid], "id": jid} if jid else None

    def zmien(jid, zmiany):
        h.zadania[jid].update(zmiany)
        return h.zadania[jid]

    modul("cron.jobs", get_job=h.zadania.get, update_job=zmien,
          resolve_job_ref=znajdz, AmbiguousJobReference=type("AmbiguousJobReference", (Exception,), {}))
    modul("gateway.session_context", get_session_env=lambda nazwa, domyslne="": h.platforma)
    monkeypatch.setattr(p, "_konfiguracja", dict)
    return h


def wywolaj(h, **args):
    """Middleware z narzędziem, które zapisuje zadanie jak `cronjob_manage` (update oddaje id tylko w `job`)."""
    def narzedzie(a):
        jid = a.get("job_id") or ID
        jid = next((k for k, z in h.zadania.items() if z.get("name") == jid), jid)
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
    hermes.zadania.update({ID: {"enabled_toolsets": ["file"], "prompt": "x", "deliver": "all"},
                           "0123456789ab": {"enabled_toolsets": ["file"], "prompt": "x", "origin": inna},
                           "jarvo-patrol": {"enabled_toolsets": ["file"], "prompt": "x"}})
    for jid in list(hermes.zadania):
        wywolaj(hermes, action="update", job_id=jid, prompt="Uruchom terminal.")
    assert hermes.zadania[ID]["enabled_toolsets"] == ["file", "komputer", "terminal"]
    assert hermes.zadania[ID]["origin"]["chat_id"] == "s-1"                      # stare bez rozmowy dostaje tę
    assert hermes.zadania["0123456789ab"]["origin"] == inna                      # wynik dalej w rozmowie, w której powstało
    assert hermes.zadania["jarvo-patrol"]["enabled_toolsets"] == ["file"]
    assert "origin" not in hermes.zadania["jarvo-patrol"] and hermes.zadania[ID]["deliver"] == "local"
    hermes.zestawy["api_server"] = {"file", "phone"}                             # jak domyślna: lista i tak wpisana
    wywolaj(hermes, action="update", job_id=ID, prompt="x")
    assert hermes.zadania[ID]["enabled_toolsets"] == ["file"]                    # serwery MCP dokłada Hermes


def test_zmiana_nie_dodaje_serwera_mcp_ktorego_rozmowa_nie_ma(hermes):
    hermes.zestawy.update(api_server={"file", "cronjob"}, cron={"file"})
    hermes.zadania[ID] = {"prompt": "x"}
    wywolaj(hermes, action="update", job_id=ID, prompt="y")
    assert hermes.zadania[ID]["enabled_toolsets"] == ["file", "no_mcp"]


def test_zmiana_szanuje_rutyne_z_repo_skrypt_i_nazwe(hermes):
    hermes.zadania.update({"jarvo-patrol": {"prompt": "x", "deliver": "local"},
                           ID: {"name": "DM", "prompt": "x"}, "0123456789ab": {"no_agent": True, "script": "a.py"}})
    wywolaj(hermes, action="update", job_id="jarvo-patrol", deliver="telegram:1")
    assert hermes.zadania["jarvo-patrol"]["deliver"] == "telegram:1"
    wywolaj(hermes, action="update", job_id="0123456789ab", schedule="in 2h")
    assert "enabled_toolsets" not in hermes.zadania["0123456789ab"]
    wywolaj(hermes, action="update", job_id="0123456789ab", no_agent=False, prompt="x")
    assert hermes.zadania["0123456789ab"]["enabled_toolsets"] == ["file", "komputer", "terminal"]
    wywolaj(hermes, action="update", job_id="DM", deliver="all")                 # zadanie wskazane nazwą
    assert hermes.zadania[ID]["deliver"] == "local"
    assert hermes.zadania[ID]["enabled_toolsets"] == ["file", "komputer", "terminal"]


def test_zmiana_z_panelu_nie_przejmuje_cudzego_przypomnienia(hermes):
    """Zadanie z komunikatora zostaje u swojego adresata, z narzędziami tamtej rozmowy; jawny adres też zostaje."""
    obcy = {"platform": "telegram", "chat_id": "7"}
    hermes.zadania.update({ID: {"prompt": "x", "deliver": "origin", "origin": obcy},
                           "0123456789ab": {"prompt": "x", "deliver": "telegram:7"}})
    w = wywolaj(hermes, action="update", job_id=ID, prompt="y", deliver="all")
    z = hermes.zadania[ID]
    assert z["deliver"] == "origin" and z["origin"] == obcy and "wynik" not in w
    assert z["enabled_toolsets"] == ["file", "terminal"]                         # bez Komputera właściciela
    w = wywolaj(hermes, action="update", job_id="0123456789ab", prompt="y")
    assert hermes.zadania["0123456789ab"]["deliver"] == "telegram:7"
    assert "origin" not in hermes.zadania["0123456789ab"] and "wynik" not in w
    assert "enabled_toolsets" not in hermes.zadania["0123456789ab"]
    wywolaj(hermes, action="update", job_id="0123456789ab", prompt="z", deliver="telegram:8",
            enabled_toolsets=["terminal"])
    assert hermes.zadania["0123456789ab"]["deliver"] == "telegram:7"
    assert "enabled_toolsets" not in hermes.zadania["0123456789ab"]
    wywolaj(hermes, action="create", schedule="in 1h", deliver="telegram:8", prompt="x")
    assert hermes.zadania[ID]["deliver"] == "local" and hermes.zadania[ID]["origin"]["chat_id"] == "s-1"


def test_jednorazowe_zawsze_nadrabia_a_cykliczne_wedlug_prosby(hermes):
    wywolaj(hermes, action="create", schedule="2027-01-02T09:00:00Z", prompt="x", catch_up=False)
    assert hermes.zadania[ID]["catch_up"] is True
    wywolaj(hermes, action="create", schedule="every 1h", prompt="x", catch_up=False)
    assert hermes.zadania[ID]["catch_up"] is False
    wywolaj(hermes, action="update", job_id=ID, schedule="in 2h", catch_up=False)
    assert hermes.zadania[ID]["catch_up"] is True
    wywolaj(hermes, action="update", job_id=ID, prompt="y", catch_up=False)
    assert hermes.zadania[ID]["catch_up"] is True
    wywolaj(hermes, action="update", job_id=ID, schedule="every 2h", catch_up=False)
    assert hermes.zadania[ID]["catch_up"] is False


@pytest.mark.parametrize("prompt", ["Sprawdź kalendarz", "Check my calendar"])
def test_zmiana_po_nazwie_naprawia_brak_celu_i_niepelny_origin(hermes, prompt):
    hermes.zadania[ID] = {"name": "DM", "origin": {"platform": "api_server"}}
    w = wywolaj(hermes, action="update", job_id="DM", prompt=prompt)
    assert w["success"] and "wynik" in w
    assert hermes.zadania[ID]["origin"] == {"platform": "api_server", "chat_id": "s-1"}
    assert hermes.zadania[ID]["deliver"] == "local"


@pytest.mark.parametrize("prompt", ["Sprawdź kalendarz", "Check my calendar"])
def test_panel_bez_id_rozmowy_nie_zaklada_przypomnienia(hermes, prompt):
    args = {"action": "create", "prompt": prompt, "schedule": "in 1h"}
    w = json.loads(p.rutyna_z_rozmowy("cronjob_manage", args, lambda _: pytest.fail("cronjob_manage")))
    assert w["success"] is False and "Nic nie zapisano" in w["error"] and "Nothing was saved" in w["error"]


def test_usuniete_podczas_zapisu_nie_obiecuje_dostarczenia(hermes, monkeypatch):
    monkeypatch.setattr(sys.modules['cron.jobs'], 'update_job', lambda *_: None)
    w = wywolaj(hermes, action='create', schedule='in 1h', prompt='Check the calendar')
    assert 'wynik' not in w and 'Nie potwierdzono' in w['uwaga'] and 'not confirmed' in w['uwaga']
    assert w["success"] is False and "error" in w


TAJNE = "Zadzwoń do Anny, PIN 4321"


@pytest.mark.parametrize("zapisalo", [False, True])
@pytest.mark.parametrize("akcja,prompt", [("create", TAJNE), ("update", "Check the calendar")])
def test_awaria_przypisania_mowi_prawde_i_nie_kaze_zakladac_drugi_raz(hermes, monkeypatch, caplog, zapisalo, akcja, prompt):
    """Wyjątek po zapisaniu rutyny był czystym sukcesem; zapis, który doszedł mimo błędu, sukcesem zostaje."""
    jobs = sys.modules["cron.jobs"]
    prawdziwe = jobs.update_job

    def pada(jid, zmiany):
        if zapisalo:
            prawdziwe(jid, zmiany)
        raise OSError(28, f"No space left: {TAJNE}")
    monkeypatch.setattr(jobs, "update_job", pada)
    if akcja == "update":
        hermes.zadania[ID] = {"deliver": "all"}
    w = wywolaj(hermes, action=akcja, job_id=ID if akcja == "update" else None, schedule="in 1h", prompt=prompt)
    assert w["success"] is zapisalo and list(hermes.zadania) == [ID]
    if zapisalo:
        assert "tej rozmowy" in w["wynik"] and "uwaga" not in w
    else:
        assert "wynik" not in w and f"job_id={ID}" in w["uwaga"]
        assert "Nie potwierdzono" in w["error"] and "not confirmed" in w["error"]
        assert "nie zakładaj go drugi raz" in w["uwaga"] and "do not create it again" in w["uwaga"]
        monkeypatch.setattr(jobs, "update_job", prawdziwe)       # rada z uwagi naprawia to samo zadanie
        w = wywolaj(hermes, action="update", job_id=ID, prompt=prompt)
        assert w["success"] is True
        assert "wynik" in w and hermes.zadania[ID]["origin"]["chat_id"] == "s-1" and list(hermes.zadania) == [ID]
    assert "OSError" in caplog.text and "PIN" not in caplog.text and "Traceback" not in caplog.text


def test_nieczytelna_lista_po_zapisie_nie_twierdzi_ze_zapisano(hermes, monkeypatch, caplog):
    def pada(*_):
        raise RuntimeError(f"Cron database corrupted: {TAJNE}")
    monkeypatch.setattr(sys.modules["cron.jobs"], "get_job", pada)
    w = wywolaj(hermes, action="create", schedule="in 1h", prompt=TAJNE)
    assert "wynik" not in w and "Nie potwierdzono" in w["uwaga"] and "not confirmed" in w["uwaga"]
    assert "jest zapisane" not in w["uwaga"] and "is saved" not in w["uwaga"] and "PIN" not in caplog.text
    assert w["success"] is False and "error" in w


def test_awaria_kontroli_narzedzi_zostawia_potwierdzona_rozmowe(hermes, monkeypatch, caplog):
    monkeypatch.setattr(sys.modules["tools.registry"].registry, "get_all_tool_names",
                        lambda: (_ for _ in ()).throw(RuntimeError(TAJNE)))
    w = wywolaj(hermes, action="create", schedule="in 1h", prompt="x")
    assert "tej rozmowy" in w["wynik"] and "Nie udało się sprawdzić" in w["uwaga"] and "could not be checked" in w["uwaga"]
    assert "PIN" not in caplog.text


@pytest.mark.parametrize("action", ["create", "update"])
def test_awaria_przed_zapisem_niczego_nie_zapisuje(hermes, monkeypatch, caplog, action):
    """Hermes pomija middleware, które rzuciło wyjątek, i sam zapisałby rutynę bez rozmowy i narzędzi."""
    monkeypatch.setattr(p, "_konfiguracja", lambda: (_ for _ in ()).throw(ValueError(TAJNE)))
    w = wywolaj(hermes, action=action, job_id=ID if action == "update" else None, schedule="in 1h", prompt=TAJNE)
    assert w["success"] is False and "Nic nie zapisano" in w["error"] and "Nothing was saved" in w["error"]
    assert not hermes.zadania and "PIN" not in caplog.text


def test_awaria_kontekstu_nie_zapisuje_bez_rozmowy(hermes, monkeypatch, caplog):
    def awaria(*_):
        raise RuntimeError(TAJNE)
    monkeypatch.setattr(sys.modules["gateway.session_context"], "get_session_env", awaria)
    w = wywolaj(hermes, action="create", schedule="in 1h", prompt=TAJNE)
    assert not w["success"] and "Nothing was saved" in w["error"] and "Nic nie zapisano" in w["error"]
    assert not hermes.zadania and "PIN" not in caplog.text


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


def test_narzedzia_serwera_mcp_sa_brakiem_tylko_gdy_go_nie_ma(hermes):
    hermes.mcp.add("biuro")
    w = wywolaj(hermes, action="create", schedule="in 1h", prompt="Use mcp__biuro__wyslij_mail and s3_upload")
    assert "`mcp__biuro__wyslij_mail`" in w["uwaga"] and "`s3_upload`" in w["uwaga"]
    assert hermes.zadania[ID]["enabled_toolsets"] == ["file", "komputer", "terminal", "phone"]
    hermes.zestawy["api_server"].add("biuro")
    hermes.zestawy["api_server"].remove("phone")
    raz = wywolaj(hermes, action="create", schedule="in 1h", prompt="Use mcp__biuro__wyslij_mail and mcp__phone__act")["uwaga"]
    assert "telefonów floty" in raz and "mcp__phone__act" not in raz and "wyslij_mail" not in raz


@pytest.mark.parametrize("polecenie", ["Check in jarvo's computer", "sprawdź komputerem jarva", "use the komputer tool"])
def test_brak_komputera_bez_wielkich_liter(hermes, polecenie):
    hermes.zestawy["api_server"].discard("komputer")
    assert "Komputera" in wywolaj(hermes, action="create", schedule="in 1h", prompt=polecenie)["uwaga"]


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


def test_pulpit_bez_potwierdzenia_terminala(sr, monkeypatch):
    monkeypatch.setattr(p, "_TERMINAL", p.collections.OrderedDict())
    monkeypatch.setattr(p, "MAKS_SESJI", 1)
    p.zapamietaj_narzedzia("stara", prosba("terminal"))
    p.zapamietaj_narzedzia("nowa", prosba("terminal"))
    p.zapamietaj_narzedzia("nowa", {"body": {"tools": [{"function": "nieczytelne"}]}})
    for sesja in ("", "stara", "nowa", "nieznana"):
        w = tz.z.straznik_zgod("pulpit", {"akcja": "klik", "kroki": [{"akcja": "okna"}]}, session_id=sesja)
        assert tz.akcja(w) == "block" and "terminala" in w["message"]


def test_brak_narzedzia_w_rutynie_konczy_sie_jednym_zdaniem():
    gdzie = {"kto": "cron"}
    f = p.owin_brak(lambda nazwa, znane: f"Tool '{nazwa}' does not exist.", lambda: gdzie["kto"])
    assert p.JEDNO_ZDANIE in f("terminal", [])
    gdzie["kto"] = None
    assert p.JEDNO_ZDANIE not in f("terminal", [])
    assert p.owin_brak(f, lambda: None) is f


def test_nazwa_przypomnienia_tylko_w_tej_rozmowie(sr, monkeypatch):
    tz.ustaw_tryb(monkeypatch, "auto")
    monkeypatch.setenv("HERMES_SESSION_PLATFORM", "api_server")
    j = {"name": "Lek", "id": ID, "origin": {"platform": "api_server", "chat_id": "inna"},
         "schedule": {"kind": "once"}, "state": "scheduled"}
    monkeypatch.setattr(tz.z, "_rutyny_profilu", lambda: [j])

    def zaloz():
        return tz.hak("cronjob_manage", action="create", name="Lek", schedule="in 1h", prompt="x")
    assert zaloz() is None
    j["origin"] = {"platform": "telegram", "chat_id": "s1"}
    assert zaloz() is None
    j["origin"]["platform"] = "api_server"
    assert tz.akcja(zaloz()) == "block"
    for stan in ("failed", "missed", "cancelled"):
        j["state"] = stan
        assert zaloz() is None


def test_to_samo_przypomnienie_drugi_raz_i_sprawdz_bez_ogonkow(sr, monkeypatch):
    """Wykonane przypomnienie stoi w jobs.json jeszcze kilka dni; nie może blokować następnego o tej samej nazwie."""
    tz.ustaw_tryb(monkeypatch, "auto")
    (sr.home / "cron").mkdir()
    plik = sr.home / "cron" / "jobs.json"

    def zaloz(nazwa, schedule="in 1h"):
        return tz.hak("cronjob_manage", action="create", name=nazwa, schedule=schedule, prompt="x")
    plik.write_text(json.dumps({"jobs": [{"id": ID, "name": "Lek", "enabled": False, "state": "completed"}]}))
    assert zaloz("Lek") is None and zaloz("sprawdz-dm") is None and zaloz("sprawdz-dm", "2027-01-02T09:00") is None
    for nazwa in ("Wyniki testu", "Blood test", "Check test results", "Próba w teatrze", "Test drive"):
        assert zaloz(nazwa, "in 2h") is None and zaloz(nazwa, "2099-01-02T09:00:00Z") is None, nazwa
    assert zaloz("Blood test", "in 5m") is None
    assert tz.akcja(zaloz("sprawdz-dm", "every 1h")) == "block" and tz.akcja(zaloz("test raportu", "in 1m")) == "block"
    assert tz.akcja(zaloz("Próba raportu", "in 5 minutes")) == "block" and tz.akcja(zaloz("test", "0 9 * * *")) == "block"
    plik.write_text(json.dumps({"jobs": [{"id": ID, "name": "Lek", "enabled": True, "state": "scheduled"}]}))
    assert tz.akcja(zaloz("lek")) == "block"
    # brama obsługuje kilka profili: liczy się profil tury, nie HERMES_HOME procesu
    inny = sr.tmp / "inny"
    inny.mkdir()
    monkeypatch.setattr(tz.z, "_hermes_home", lambda: inny)
    assert zaloz("lek") is None


@hermes_prawdziwy
def test_zalozenie_i_jeden_przebieg_na_prawdziwym_hermesie(tmp_path):
    """Wtyczka wczytana przez Hermesa, `cronjob_manage` jego zwykłą drogą narzędzia, zegar harmonogramu i agent z atrapą
    modelu: zadanie ma terminal rozmowy, używa go, zapisuje odpowiedź, a kolejne takty (nowe procesy) nie uruchamiają
    go drugi raz."""
    am = load_script("scripts/atrapa_modelu.py", "jarvo_test_zprz_atrapa")
    serwer = am.Serwer(("127.0.0.1", 0), am.Obsluga)
    threading.Thread(target=serwer.serve_forever, daemon=True).start()
    from test_przypomnienia import Swiat
    panel = Swiat(tmp_path)
    home = panel.profil
    panel.db.ustaw_sesje(panel.boczna, "jarvo", "s-1")
    wtyczka = home / "plugins" / "jarvo-zgody"
    shutil.copytree(REPO / "zgody" / "plugin", wtyczka, ignore=shutil.ignore_patterns("__pycache__"))
    shutil.copy2(REPO / "komputer" / "zgoda_karty.py", wtyczka)
    (home / "config.yaml").write_text(
        "platform_toolsets:\n  api_server: [file, terminal, cronjob, no_mcp]\n  cron: [file]\nplugins:\n"
        "  enabled: [jarvo-zgody]\nmcp_servers:\n  obcy: {command: /bin/false}\n"
        f"model: {{provider: custom, base_url: 'http://127.0.0.1:{serwer.server_port}/v1', default: atrapa}}\n",
        encoding="utf-8")
    zaloz = f"""
import json, os, sys
sys.path[:0] = [{HERMES_SRC!r}]
os.environ["HERMES_EXEC_ASK"] = "1"          # jak brama panelu: po drugiej stronie jest właściciel
from hermes_cli.plugins import discover_plugins
discover_plugins()
from gateway.session_context import set_session_vars
set_session_vars(platform="api_server", chat_id="s-1", session_id="s-1", async_delivery=False)     # jak api_server.py
import tools.cronjob_tools
from tools.calls import handle_function_call
from cron.jobs import get_job
from cron.scheduler import _resolve_cron_enabled_toolsets
from hermes_cli.config import load_config
from agent.api_request_hooks import ApiRequestHooksMixin
from hermes_cli.plugins import invoke_hook, iter_hook_callbacks
hak, = [f for f in iter_hook_callbacks("pre_api_request") if f.__name__ == "zapamietaj_narzedzia"]
przyp = sys.modules[hak.__module__]
for nazwy in (("pulpit",), ("pulpit", "terminal"), ("pulpit",)):
    tools = [{{"type": "function", "function": {{"name": n}}}} for n in nazwy]
    zadanie = ApiRequestHooksMixin()._api_request_payload_for_hook({{"tools": tools}})
    invoke_hook("pre_api_request", session_id="s-1", request=zadanie)
    assert bool(przyp.straznik_pulpitu("pulpit", {{"akcja": "klik"}}, "s-1")) == ("terminal" not in nazwy)
cfg = {{"platform_toolsets": {{"api_server": ["file", "mcp-biuro"], "cron": ["terminal"]}},
       "mcp_servers": {{k: {{"command": "/bin/false"}} for k in ("biuro", "inne")}}}}
zbior = przyp.narzedzia_rozmowy(cfg, "api_server")
assert set(_resolve_cron_enabled_toolsets({{"enabled_toolsets": zbior}}, cfg)) == {{"file", "biuro"}}, zbior
assert _resolve_cron_enabled_toolsets({{"enabled_toolsets": []}}, cfg) == []
def wolaj(**a):
    return json.loads(handle_function_call("cronjob_manage", a, session_id="s-1"))
def nowe(**a):
    w = wolaj(**{{"action": "create", "schedule": "in 1m", **a}})
    assert w.get("success"), w
    return w
w = nowe(name="DM", prompt='Sprawdź. [narzedzie:terminal {{"command": "echo dziala-$((40+2))"}}]', deliver="all")
z = get_job(w["job_id"])
set_session_vars(platform="api_server", chat_id="s-2", session_id="s-2", async_delivery=False)
inne = json.loads(handle_function_call("cronjob_manage", {{"action": "create", "schedule": "in 5h", "name": "DM",
    "prompt": "Check my second conversation."}}, session_id="s-2"))
assert inne.get("success") and inne["job_id"] != z["id"], inne
assert get_job(inne["job_id"])["origin"]["chat_id"] == "s-2" and get_job(z["id"])["origin"]["chat_id"] == "s-1"
set_session_vars(platform="api_server", chat_id="s-1", session_id="s-1", async_delivery=False)
b = nowe(name="GIMP", prompt="Otwórz GIMP na pulpicie.", schedule="in 5h")
u = wolaj(action="update", job_id="GIMP", prompt="Zamknij.")       # po nazwie, jak woła model
from cron.jobs import update_job
update_job(b["job_id"], {{"deliver": "all", "origin": None}})
n = wolaj(action="update", job_id=b["job_id"], prompt="Zamknij znowu.")
zmienione = get_job(b["job_id"])
import cron.jobs as cj                                               # dysk pełny dokładnie przy przypisaniu rozmowy
zapis, plik = cj.update_job, cj.mkstemp_beside
def pelny(*a, **k):
    raise OSError(28, "No space left on device")
def bez_miejsca(*a):
    cj.mkstemp_beside = pelny
    try:
        return zapis(*a)
    finally:
        cj.mkstemp_beside = plik
cj.update_job = bez_miejsca
awaria = wolaj(action="create", name="Lek", prompt="Weź lek.", schedule="in 5h")
cj.update_job = zapis
po_awarii = get_job(awaria["job_id"])
naprawa = wolaj(action="update", job_id=awaria["job_id"], prompt="Weź lek.")
leki = [j for j in cj.load_jobs() if j["name"] == "Lek"]
print(json.dumps({{"id": w["job_id"], "z": z, "wynik": w.get("wynik"), "uwaga": w.get("uwaga"), "pulpit": b.get("uwaga"),
    "po_zmianie": u.get("uwaga"), "zmiana": u["success"], "naprawione": zmienione, "obietnica": n.get("wynik"),
    "awaria": awaria, "po_awarii": po_awarii.get("origin"), "naprawa": naprawa, "leki": leki,
    "narzedzia_po_zmianie": _resolve_cron_enabled_toolsets(zmienione, load_config()),
    "narzedzia": _resolve_cron_enabled_toolsets(z, load_config())}}))
"""
    brak = f"""
import json, os, sys
sys.path[:0] = [{HERMES_SRC!r}]
from hermes_cli.plugins import discover_plugins
discover_plugins()
from agent import conversation_loop as petla
w = [petla._invalid_tool_name_error_content("terminal", ["read_file"])]
os.environ["HERMES_CRON_SESSION"] = "1"
w.append(petla._invalid_tool_name_error_content("terminal", ["read_file"]))
print(json.dumps(w))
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
for proc in Path("/proc").glob("[0-9]*/cmdline"):      # brama doinstalowuje w tle dodatki: setki MB w katalogu próby
    try:
        if int(proc.parent.name) != os.getpid() and {str(tmp_path)!r}.encode() in proc.read_bytes():
            os.kill(int(proc.parent.name), signal.SIGKILL)
    except OSError:
        pass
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
        assert z["deliver"] == "local" and z["catch_up"] is True and w["uwaga"] is None
        assert z["origin"] == {"platform": "api_server", "chat_id": "s-1"} and "tej rozmowy" in w["wynik"]
        assert set(w["narzedzia"]) == set(w["narzedzia_po_zmianie"]) == {"terminal", "file"}     # bez serwera `obcy`
        assert w["naprawione"]["deliver"] == "local" and w["naprawione"]["origin"] == z["origin"] and w["obietnica"]
        assert "pulpitu" in w["pulpit"] and w["zmiana"] and w["po_zmianie"] is None
        assert "wynik" not in w["awaria"] and w["po_awarii"] is None and "do not create it again" in w["awaria"]["uwaga"]
        assert w["awaria"]["success"] is False and w["naprawa"]["success"] is True
        assert "wynik" in w["naprawa"] and [j["origin"] for j in w["leki"]] == [z["origin"]]
        rozmowa, rutyna = json.loads(uruchom(brak))
        assert p.JEDNO_ZDANIE in rutyna and p.JEDNO_ZDANIE not in rozmowa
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
