"""`jarvo telefon on|off|status|przydziel|zabierz` (jarvo/telefon.py, docs/MOBILE.md „Telefon przez PHONEUSE”):
serwer MCP PHONEUSE w zainstalowanym profilu jarvo (wszystkie narzędzia) i u agenta biznesowego z przydziałem
(jeden telefon).

Bez telefonu i bez Hermesa: instalacja to katalog tymczasowy z `program/current.json` (kod tego repo), PHONEUSE to
katalog z pustym `tools/phone_mcp.py`, Python serwera to atrapa (tests/atrapy.py), która drukuje wersję mcp, a YAML
profili pisze prawdziwy kod install_fleet.ustaw_klucze_profilu Pythonem testów (zamiast Pythona Hermesa). Restart bramy
to atrapa, która zapisuje wywołania.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import sqlite3
import subprocess
import sys
import time
from pathlib import Path

import atrapy
import pytest
import yaml

from conftest import REPO

sys.path.insert(0, str(REPO))
from jarvo import android, sciezki, srodowisko, telefon  # noqa: E402

PROFILE = ("jarvo",)
CONFIG = "model:\n  default: x\nmcp_servers: {}\n"


def test_zrestartuj_brame_przez_nadzorce(monkeypatch, tmp_path):
    from jarvo import instalator, nadzorca
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "root")})
    zlecone: list[str] = []

    class Klient:
        def restart(self, nazwa):
            zlecone.append(nazwa)

    monkeypatch.setattr(nadzorca, "polacz", lambda _u: Klient())
    monkeypatch.setattr(instalator, "stan_serwisu", lambda _u: ({"uslugi": {"brama": {"stan": "dziala", "pid": 7}}},
                                                                 ""))
    assert nadzorca.zrestartuj_brame(u) == "zrestartowana" and zlecone == ["brama"]
    u.dane.mkdir(parents=True, exist_ok=True)
    monkeypatch.setenv("HERMES_HOME", str(u.dane))
    (u.dane / "gateway_state.json").write_text('{"gateway_state":"running","active_agents":1}', encoding="utf-8")
    assert nadzorca.zrestartuj_brame(u).startswith("blad:") and zlecone == ["brama"]
    (u.dane / "gateway_state.json").write_text("{", encoding="utf-8")
    assert nadzorca.zrestartuj_brame(u).startswith("blad:") and zlecone == ["brama"]
    monkeypatch.setattr(instalator, "stan_serwisu", lambda _u: ({"uslugi": {"brama": {"stan": "zatrzymana"}}}, ""))
    assert nadzorca.zrestartuj_brame(u) == "nie_dziala" and zlecone == ["brama"]
    monkeypatch.setattr(instalator, "stan_serwisu", lambda _u: (None, "nie działa"))
    monkeypatch.setattr(nadzorca, "brama_gotowa", lambda _d: True)
    assert nadzorca.zrestartuj_brame(u) == "bez_nadzorcy"
    monkeypatch.setattr(nadzorca, "brama_gotowa", lambda _d: False)
    assert nadzorca.zrestartuj_brame(u) == "nie_dziala"


@pytest.fixture
def inst(tmp_path, monkeypatch):
    root = tmp_path / "Jarvo"
    u = sciezki.uklad({"JARVO_ROOT": str(root)})
    for k in u.katalogi():
        k.mkdir(parents=True, exist_ok=True)
    (u.program / "current.json").write_text(json.dumps({"app": str(REPO)}), encoding="utf-8")
    for agent in PROFILE:
        p = u.dane / "profiles" / agent / "config.yaml"
        p.parent.mkdir(parents=True)
        p.write_text(CONFIG, encoding="utf-8")
    phoneuse = tmp_path / "PHONEUSE"
    (phoneuse / "tools").mkdir(parents=True)
    (phoneuse / "tools" / "phone_mcp.py").write_text("# atrapa z PHONEUSE_TASK_PROVIDERS\n", encoding="utf-8")
    python = atrapy.program(tmp_path / "venv", "python", 'print("2.3.0")\n')
    adb = tmp_path / "pt" / "adb"
    for z in (*srodowisko.ZNACZNIKI_FLOTY, "HERMES_HOME"):
        monkeypatch.delenv(z, raising=False)
    monkeypatch.setenv("JARVO_JEZYK", "pl")
    restarty: list = []
    dom = tmp_path / "dom właściciela"                                 # prawdziwy katalog domowy (~/.phoneuse)
    dom.mkdir()
    monkeypatch.setenv(telefon.DOM, str(dom))
    monkeypatch.setattr(telefon, "_python_hermesa", lambda _u: Path(sys.executable))
    monkeypatch.setattr(telefon, "zrestartuj_brame", lambda _u: restarty.append(1) or "zrestartowana")
    monkeypatch.setattr(android, "adb", lambda _u: adb)
    return argparse.Namespace(u=u, phoneuse=phoneuse, python=python, adb=adb, restarty=restarty, tmp=tmp_path, dom=dom)


def jarvo(inst, *argv: str) -> int:
    p = argparse.ArgumentParser()
    telefon.dodaj_polecenia(p.add_subparsers())
    a = p.parse_args(["telefon", *argv])
    return a.funkcja(inst.u, a)


def wlacz(inst, *extra: str) -> int:
    return jarvo(inst, "on", "--phoneuse", str(inst.phoneuse), "--python", str(inst.python), *extra)


def wpis(inst, agent: str):
    cfg = yaml.safe_load((inst.u.dane / "profiles" / agent / "config.yaml").read_text(encoding="utf-8"))
    return (cfg.get("mcp_servers") or {}).get("phone")


def kanban(db: Path, karty: list[tuple[str, str, str, str]]) -> None:
    db.parent.mkdir(parents=True, exist_ok=True)
    c = sqlite3.connect(db)
    c.execute("CREATE TABLE tasks (id TEXT, title TEXT, assignee TEXT, status TEXT, started_at INTEGER)")
    c.executemany("INSERT INTO tasks VALUES (?, ?, ?, ?, 1)", karty)
    c.commit()
    c.close()


def test_on_wpisuje_serwer_wszystkie_narzedzia_i_restartuje_raz(inst):
    assert wlacz(inst, "--telefon", "pixel") == 0
    st = telefon.stan_telefonu(inst.u)
    assert st["wlaczony"] is True and st["telefon"] == "pixel" and st["dom"] == str(inst.dom)
    assert st["serwer"] == str(inst.phoneuse / "tools" / "phone_mcp.py")
    w = wpis(inst, "jarvo")
    assert "include" not in w["tools"]                              # Jarvo: wszystkie narzędzia, także act i batch
    assert w["command"] == str(inst.python) and w["args"] == [st["serwer"]]
    assert w["env"] == {"ADB": str(inst.adb), "PHONEUSE_PHONE": "pixel", telefon.DOM: str(inst.dom)}
    assert (w["trust"], w["timeout"], w["lazy"]) == ("full", 360, True)
    # Hermes czyta te flagi tylko z `tools` (bez nich 4 zbędne narzędzia list_resources, read_resource, …)
    assert (w["tools"]["resources"], w["tools"]["prompts"]) == (False, False)
    assert "resources" not in w and "prompts" not in w
    assert inst.restarty == [1]
    assert wlacz(inst, "--telefon", "pixel") == 0                   # to samo drugi raz: bez restartu bramy
    assert inst.restarty == [1]
    s = telefon.opis_stanu(inst.u)                                   # status czyta YAML profili tym samym kodem
    assert s["sdk"] == "2.3.0" and s["adb"] == str(inst.adb) and s["profile"]["jarvo"]["tools"] == w["tools"]


def test_wykonawca_dostaje_model_profilu_i_klucz_jako_zmienna(inst):
    """`task` (wykonawca kroków PHONEUSE) dostaje API i model głównego modelu profilu, a klucz tylko jako `${ZMIENNA}`,
    którą Hermes podstawia ze środowiska bramy; dostawca bez API dla wykonawcy: bez tych zmiennych."""
    cfg = inst.u.dane / "profiles" / "jarvo" / "config.yaml"
    cfg.parent.mkdir(parents=True, exist_ok=True)
    cfg.write_text("model:\n  provider: commandcode\n  default: deepseek/deepseek-v4.1-flash\n", encoding="utf-8")
    assert wlacz(inst) == 0
    env = wpis(inst, "jarvo")["env"]
    assert env["PHONEUSE_TASK_URL"] == "https://api.commandcode.ai/provider/v1"
    assert env["PHONEUSE_TASK_MODEL"] == "deepseek/deepseek-v4.1-flash"
    assert env["PHONEUSE_TASK_KEY"] == "${COMMANDCODE_API_KEY}"
    cfg.write_text("model:\n  provider: local-ai\n  default: qwen\n", encoding="utf-8")
    assert not any(k.startswith("PHONEUSE_TASK") for k in telefon.klucze_profili(inst.u)["jarvo"][telefon.KLUCZ]["env"])


SZYBKI = {"name": "neon", "url": "https://szybki.example/v1", "model": "flash", "key_env": "SZYBKI_KLUCZ",
          "key_file": "/klucze/szybki"}


def lista_dostawcow(inst, tresc) -> Path:
    plik = inst.u.dane.joinpath(*telefon.DOSTAWCY_WYKONAWCY)
    plik.parent.mkdir(parents=True, exist_ok=True)
    plik.write_text(tresc if isinstance(tresc, str) else json.dumps(tresc), encoding="utf-8")
    return plik


def test_lokalni_dostawcy_w_profilu_i_diagnozie(inst):
    lista = [{"url": url, "model": "m", "key_env": "K"} for url in (
        "http://localhost:8000", "http://127.0.0.1/v1", "http://[::1]:8080/v1", "https://[2001:db8::2]/api")]
    lista_dostawcow(inst, lista)
    assert wlacz(inst) == 0
    assert json.loads(wpis(inst, "jarvo")["env"]["PHONEUSE_TASK_PROVIDERS"]) == lista
    nazwy = ["localhost", "127.0.0.1", "::1", "2001:db8::2"]
    assert telefon.opis_stanu(inst.u)["szybcy_dostawcy"] == nazwy
    assert ", ".join(nazwy) in telefon.sprawdzenia(inst.u)[0]["opis"]


@pytest.mark.parametrize("adres", [
    "api\nsekret", "api/v 1", "api\t", "api:0", "api:", "api:65536", "api:abc", "api\\x",
    "[::1]x", "[::1", "[1:::2]", "999.1.1.1", "a..b", "api/%xx", "user:sekret@api", "api?sekret", "api/#sekret",
])
def test_zly_adres_uniewaznia_cala_liste(inst, adres):
    lista_dostawcow(inst, [SZYBKI, {**SZYBKI, "url": "https://" + adres}])
    lista, blad = telefon.szybcy_dostawcy(inst.u)
    assert not lista and "nr 2" in blad and "sekret" not in blad


@pytest.mark.parametrize("jezyk,popraw,aktualizuj", [
    ("pl", "Popraw", "Zaktualizuj PHONEUSE"), ("en", "Fix", "Update PHONEUSE")])
def test_doctor_rada_dla_listy_i_sterownika(inst, monkeypatch, capsys, jezyk, popraw, aktualizuj):
    monkeypatch.setenv("JARVO_JEZYK", jezyk)
    lista_dostawcow(inst, [{**SZYBKI, "url": "https://api/v1?key=sekret"}])
    assert wlacz(inst) == 0 and jarvo(inst, "status", "--json") == 0
    w = telefon.sprawdzenia(inst.u)[0]
    assert w["stan"] == "uwaga" and popraw in w["rada"] and "jarvo telefon on" in w["rada"]
    assert "sekret" not in str(w) + "".join(capsys.readouterr())
    lista_dostawcow(inst, [SZYBKI])
    (inst.phoneuse / "tools" / "phone_mcp.py").write_text("# old", encoding="utf-8")
    w = telefon.sprawdzenia(inst.u)[0]
    assert w["stan"] == "uwaga" and aktualizuj in w["rada"] and "jarvo telefon on" in w["rada"]


def test_restart_domyslnie_w_jezyku_uzytkownika(inst, monkeypatch, capsys):
    monkeypatch.setenv("JARVO_JEZYK", "en")
    assert telefon.restart_gdy_wolno(inst.u, "Local AI") == 0
    assert "gateway was restarted" in capsys.readouterr().out
    assert telefon.restart_gdy_wolno(inst.u, "Local AI", jezyk="pl") == 0
    assert "Brama Jarva zrestartowana" in capsys.readouterr().out


def test_wykonawca_pyta_najpierw_szybkich_dostawcow(inst, capsys):
    """Lista z konfig/telefon-wykonawcy.json idzie do serwera (klucze zostają w swoich plikach), a dostawca głównego
    modelu stoi za nią jako zapas; zmiana modelu profilu zmienia zapas przy następnym zapisie."""
    cfg = telefon.config_profilu(inst.u, "jarvo")
    cfg.write_text("model:\n  provider: commandcode\n  default: deepseek/deepseek-v4.1-flash\n", encoding="utf-8")
    lista = [SZYBKI, {"url": "https://drugi.example:8443/v1", "model": "m", "key_env": "K2", "extra": {"top_p": 0.5}}]
    plik = lista_dostawcow(inst, lista)
    assert wlacz(inst) == 0
    env = wpis(inst, "jarvo")["env"]
    assert json.loads(env["PHONEUSE_TASK_PROVIDERS"]) == lista
    assert env["PHONEUSE_TASK_MODEL"] == "deepseek/deepseek-v4.1-flash"
    capsys.readouterr()
    assert jarvo(inst, "status") == 0
    out = capsys.readouterr().out
    assert "szybcy dostawcy dla task: neon, drugi.example" in out
    assert "task: szybcy dostawcy → deepseek/deepseek-v4.1-flash" in out
    assert "szybcy dostawcy: neon, drugi.example" in telefon.sprawdzenia(inst.u)[0]["opis"]
    # inny model główny: bez API dla wykonawcy zostają sami szybcy dostawcy
    cfg.write_text(cfg.read_text(encoding="utf-8").replace("commandcode", "openai-codex", 1), encoding="utf-8")
    assert wlacz(inst) == 0
    env = wpis(inst, "jarvo")["env"]
    assert json.loads(env["PHONEUSE_TASK_PROVIDERS"]) == lista and "PHONEUSE_TASK_MODEL" not in env
    capsys.readouterr()
    assert jarvo(inst, "status") == 0 and "szybcy dostawcy → bez zapasu" in capsys.readouterr().out
    plik.unlink()                                                        # bez listy wpis jest jak dawniej
    assert wlacz(inst) == 0 and "PHONEUSE_TASK_PROVIDERS" not in wpis(inst, "jarvo")["env"]


@pytest.mark.parametrize("tresc,powod", [
    ("[{\"name\": ", "JSON"), ("{\"name\": \"neon\"}", "lista"), ([SZYBKI, "neon"], "nr 2"),
    ([{**SZYBKI, "url": "ftp://x"}], "nr 1"), ([{**SZYBKI, "key_env": "sk-tajny-klucz"}], "nr 1"),
    ([{k: v for k, v in SZYBKI.items() if k != "model"}], "nr 1"), ([{**SZYBKI, "extra": [1]}], "nr 1"),
    ([{**SZYBKI, "extra": None}], "nr 1"),
    ([{**SZYBKI, "first_s": "chwila"}], "nr 1"), ([{**SZYBKI, "first_s": True}], "nr 1"),
    ([{**SZYBKI, "first_s": -1}], "nr 1"), ([{**SZYBKI, "first_s": float("nan")}], "nr 1"),
    ([{**SZYBKI, "first_s": float("inf")}], "nr 1"), ([{**SZYBKI, "extra": [["a", 1]]}], "nr 1"),
    ([{**SZYBKI, "model": {"nazwa": "x"}}], "nr 1"), ([{**SZYBKI, "model": "  "}], "nr 1"),
    ([{**SZYBKI, "key_file": 5}], "nr 1"), ([{**SZYBKI, "name": ["neon"]}], "nr 1"), ([{**SZYBKI, "url": 5}], "nr 1"),
])
def test_uszkodzona_lista_nie_zabiera_zapasu(inst, capsys, tresc, powod):
    """PHONEUSE odrzuca całą listę z jednym złym wpisem i nie pyta wtedy nikogo, więc takiej nie dostaje: `task` działa
    na dostawcy głównego modelu, a właściciel widzi, co poprawić. Komunikat nie cytuje pliku."""
    telefon.config_profilu(inst.u, "jarvo").write_text("model:\n  provider: commandcode\n  default: m\n", encoding="utf-8")
    plik = lista_dostawcow(inst, tresc)
    assert wlacz(inst) == 0
    env = wpis(inst, "jarvo")["env"]
    assert "PHONEUSE_TASK_PROVIDERS" not in env and env["PHONEUSE_TASK_MODEL"] == "m"
    err = capsys.readouterr().err
    assert "telefon-wykonawcy.json" in err and powod in err and "tajny" not in err
    w = telefon.sprawdzenia(inst.u)[0]
    assert w["stan"] == "uwaga" and powod in w["opis"]
    lista_dostawcow(inst, [SZYBKI])                                      # poprawiona wraca
    assert wlacz(inst) == 0 and json.loads(wpis(inst, "jarvo")["env"]["PHONEUSE_TASK_PROVIDERS"]) == [SZYBKI]
    assert telefon.sprawdzenia(inst.u)[0]["stan"] == "ok"


def test_plik_zepsuty_po_wlaczeniu_nie_psuje_dzialajacej_listy(inst, capsys):
    """PHONEUSE z zepsutym plikiem nie pyta nikogo, więc nie może czytać pliku, który ktoś właśnie poprawia."""
    plik = lista_dostawcow(inst, [SZYBKI])
    assert wlacz(inst) == 0
    env = wpis(inst, "jarvo")["env"]
    plik.write_text("[{", encoding="utf-8")
    assert str(plik) not in json.dumps(env) and json.loads(env["PHONEUSE_TASK_PROVIDERS"]) == [SZYBKI]
    capsys.readouterr()
    assert jarvo(inst, "status") == 0 and "poprawny JSON" in capsys.readouterr().out
    lista_dostawcow(inst, [{**SZYBKI, "model": "nowy"}])                   # poprawna, ale jeszcze nie działa
    assert telefon.opis_stanu(inst.u)["stara_lista"] == ["jarvo"]
    assert jarvo(inst, "status") == 0 and "zmieniła się po ostatnim jarvo telefon on" in capsys.readouterr().out
    assert wlacz(inst) == 0 and telefon.opis_stanu(inst.u)["stara_lista"] == []


def test_status_mowi_ze_sterownik_nie_zna_listy(inst, monkeypatch, capsys):
    serwer = inst.phoneuse / "tools" / "phone_mcp.py"
    nowy = serwer.read_text(encoding="utf-8")
    serwer.write_text("PROVIDER = {'url': os.environ.get('PHONEUSE_TASK_URL')}\n", encoding="utf-8")   # starsze wydanie
    assert wlacz(inst) == 0 and "nie obsługuje" not in "".join(capsys.readouterr())     # bez listy nie ma o czym mówić
    lista_dostawcow(inst, [SZYBKI])
    assert wlacz(inst) == 0 and "nie obsługuje listy szybkich dostawców" in capsys.readouterr().err
    assert jarvo(inst, "status") == 0 and "nie obsługuje listy szybkich dostawców" in capsys.readouterr().out
    assert telefon.sprawdzenia(inst.u)[0]["stan"] == "uwaga"
    monkeypatch.setenv("JARVO_JEZYK", "en")
    assert jarvo(inst, "status", "--json") == 0
    assert "does not support the list" in json.loads(capsys.readouterr().out)["uwaga_dostawcow"]
    serwer.write_text(nowy, encoding="utf-8")
    assert telefon.opis_stanu(inst.u)["uwaga_dostawcow"] is None and telefon.sprawdzenia(inst.u)[0]["stan"] == "ok"


def test_ponowne_on_zostawia_adresy_i_numery(inst):
    """Bez `adresy` strażnik nie rozpoznaje telefonów w poleceniach adb, a `spis` nie ma czego mierzyć."""
    stare = {"adresy": {"first": "100.99.0.1:5555"}, "numery": {"first": "600100200"}, "profile": {BIZNES: "first"}}
    telefon.zapisz_stan(inst.u, stare)
    assert wlacz(inst, "--telefon", "first") == 0 and jarvo(inst, "off") == 0 and wlacz(inst) == 0
    st = telefon.stan_telefonu(inst.u)
    assert {k: st[k] for k in stare} == stare and st["wlaczony"] is True


@pytest.mark.parametrize("praca,wynik", [
    ({"opis": ["Jarvo: rozmowa"], "at": -3600}, "nie_sprawdze"),            # panel stanął w trakcie pracy
    ({"opis": ["s:op: rozmowa"], "at": -3600}, "zrestartowana"), ({"opis": [], "at": -3600}, "zrestartowana"),
    ({"opis": ["Jarvo: rozmowa"], "at": -5}, "praca"),
    ({"opis": [{"agent": "jarvo"}], "at": -5}, "nie_sprawdze"), ({"opis": [], "at": True}, "nie_sprawdze")])
def test_restart_bramy_a_stary_albo_dziwny_zapis_pracy(inst, praca, wynik):
    """Panel, który nie odświeża praca.json, nie dowodzi, że brama skończyła pracę."""
    plik = inst.u.dane / "jarvo" / "state" / "praca.json"
    plik.parent.mkdir(parents=True, exist_ok=True)
    at = praca["at"]
    plik.write_text(json.dumps({**praca, "at": at if at is True else time.time() + at}), encoding="utf-8")
    assert telefon.restart_bramy_gdy_wolno(inst.u)[0] == wynik
    assert inst.restarty == ([1] if wynik == "zrestartowana" else [])


@pytest.mark.parametrize("jezyk,komunikat", [("pl", "nie restartuję bramy"), ("en", "gateway is not restarted")])
@pytest.mark.parametrize("dane", [
    {"opis": 123}, {"opis": "jarvo"}, {"opis": ["Jarvo: rozmowa"], "at": "NaN"},
    {"opis": [], "at": 10**400}, {"opis": [], "aktywne": 1},
    {"opis": ["s:op: rozmowa"], "aktywne": 2}, {"opis": ["  "]},
])
def test_niepewna_praca_wstrzymuje_restart_bez_bledu_polecenia(inst, monkeypatch, capsys, jezyk, komunikat, dane):
    monkeypatch.setenv("JARVO_JEZYK", jezyk)
    plik = inst.u.dane / "jarvo" / "state" / "praca.json"
    plik.parent.mkdir(parents=True, exist_ok=True)
    plik.write_text(json.dumps({"at": time.time(), **dane}), encoding="utf-8")
    assert telefon.restart_gdy_wolno(inst.u, "PHONEUSE") == 0
    out = capsys.readouterr().out
    assert komunikat in out and "praca.json" in out and not inst.restarty


def test_brak_dostepu_do_tablic_wstrzymuje_restart(inst, monkeypatch):
    boards = inst.u.dane / "kanban" / "boards"
    skanuj = os.scandir

    def bez_tablic(sciezka):
        if sciezka == boards:
            raise PermissionError("boards")
        return skanuj(sciezka)

    monkeypatch.setattr(os, "scandir", bez_tablic)
    assert telefon.restart_bramy_gdy_wolno(inst.u)[0] == "nie_sprawdze"
    assert not inst.restarty


def test_odmowa_zostawia_poprzednie_ustawienie(inst, monkeypatch):
    lista_dostawcow(inst, [SZYBKI])
    assert wlacz(inst, "--telefon", "pixel") == 0
    stan, cfg = (inst.u.stan / telefon.STAN).read_bytes(), telefon.config_profilu(inst.u, "jarvo").read_bytes()
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_1")                      # agent
    assert wlacz(inst, "--telefon", "inny") == 1 and jarvo(inst, "off") == 1
    monkeypatch.delenv("HERMES_KANBAN_TASK")
    assert wlacz(inst, "--telefon", "zła nazwa") == 2
    assert jarvo(inst, "on", "--phoneuse", str(inst.tmp / "nie-ma"), "--python", str(inst.python)) == 1
    assert (inst.u.stan / telefon.STAN).read_bytes() == stan
    assert telefon.config_profilu(inst.u, "jarvo").read_bytes() == cfg


def test_serwer_nie_usypia_a_stary_wpis_sie_poprawia(inst):
    """Hermes 1.0.8 po uśpieniu serwera (`idle_timeout_seconds`) nie daje jego narzędzi następnej sesji ani rutynie."""
    assert wlacz(inst) == 0
    cfg = telefon.config_profilu(inst.u, "jarvo")
    dane = yaml.safe_load(cfg.read_text(encoding="utf-8"))
    dane["mcp_servers"]["phone"]["idle_timeout_seconds"] = 900           # wpis z poprzedniej wersji
    cfg.write_text(yaml.safe_dump(dane), encoding="utf-8")
    restarty = len(inst.restarty)
    assert telefon.ustaw_w_profilach(inst.u, telefon.klucze_profili(inst.u)) == ["jarvo"]     # to samo robi jarvo update
    assert "idle_timeout_seconds" not in wpis(inst, "jarvo") and len(inst.restarty) == restarty
    web = yaml.safe_load((REPO / "profiles" / "jarvo-web" / "config.yaml").read_text(encoding="utf-8"))
    assert all("idle_timeout_seconds" not in s for s in web["mcp_servers"].values())


# także słowa bez polskich liter; nazwy poleceń (`jarvo telefon spis`) i pliku listy zostają
POLSKIE = re.compile(r"[ąćęłńóśźż„”]|\b(?:brak|pliku|plik|serwer|narzędzia|tylko|telefon(?! (?:on|off|spis|status|przydziel"
                     r"|zabierz)\b| \(PHONEUSE\)|-wykonawcy|\.json)|przydziały|szybcy|dostawcy|nie|jest|potem|albo|katalog|adres|numer"
                     r"|konta|pomiar|nieznany|aplikacji|uwaga(?!'))\b", re.I)


def test_polecenia_po_angielsku(inst, monkeypatch, capsys):
    monkeypatch.setenv("JARVO_JEZYK", "en")
    profil_biznesowy(inst)
    lista_dostawcow(inst, "{")
    assert wlacz(inst) == 0 and jarvo(inst, "przydziel", BIZNES, "fb") == 0 and jarvo(inst, "status") == 0
    lista_dostawcow(inst, [SZYBKI])
    assert jarvo(inst, "status") == 0 and jarvo(inst, "zabierz", BIZNES) == 0
    assert jarvo(inst, "przydziel", "jarvo", "fb") == 2 and jarvo(inst, "przydziel", BIZNES, "zła nazwa") == 2
    assert jarvo(inst, "on", "--phoneuse", str(inst.tmp / "nie-ma")) == 1 and jarvo(inst, "off") == 0
    assert jarvo(inst, "spis") == 1 and jarvo(inst, "status") == 0
    print(telefon.sprawdzenia(inst.u))                                   # wyłączony
    assert wlacz(inst) == 0 and jarvo(inst, "przydziel", BIZNES, "fb") == 0
    print(telefon.sprawdzenia(inst.u))                                   # włączony, z przydziałem i dostawcami
    inst.python.unlink()
    assert jarvo(inst, "status") == 0
    print(telefon.sprawdzenia(inst.u))                                   # bez Pythona PHONEUSE
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_1")
    assert jarvo(inst, "off") == 1
    tekst = "".join(capsys.readouterr())
    tekst = tekst.replace(str(inst.tmp / "nie-ma"), "").replace(str(inst.tmp), "").replace("'zła nazwa'", "")
    assert "Phones for the team are on" in tekst and "it is not valid JSON" in tekst and "fast providers for task: neon" in tekst
    assert "Jarvo's gateway was restarted" in tekst and "Refused: only the owner" in tekst
    assert not POLSKIE.findall(tekst)


def test_serwer_na_karcie_widzi_phoneuse_wlasciciela(inst, monkeypatch):
    """Regresja t_15a3d38c (14.11): pracownik karty ma HOME=<dane>/home, a PHONEUSE czyta ~/.phoneuse przez katalog
    domowy. Wpis serwera daje mu prawdziwy dom z chwili `on`, także gdy config powstaje w procesie z HOME floty."""
    phoneuse = inst.dom / ".phoneuse"
    phoneuse.mkdir()
    (phoneuse / "body_token").write_text("atrapa\n", encoding="utf-8")   # atrapa tokenu w katalogu testu
    assert wlacz(inst) == 0
    dom_karty = inst.u.dane / "home"
    dom_karty.mkdir(parents=True, exist_ok=True)
    monkeypatch.setenv(telefon.DOM, str(dom_karty))                     # jarvo update z procesu floty
    w = telefon.klucze_profili(inst.u)["jarvo"][telefon.KLUCZ]
    assert w["env"][telefon.DOM] == str(inst.dom)
    # serwer jak go startuje Hermes: otoczenie pracownika karty, na wierzchu `env` wpisu (mcp_tool_config)
    env = {**os.environ, telefon.DOM: str(dom_karty), **w["env"]}
    kod = "import os; print(open(os.path.expanduser('~/.phoneuse/body_token')).read().strip())"
    wynik = subprocess.run([sys.executable, "-c", kod], env=env, capture_output=True, text=True, timeout=60)
    assert wynik.returncode == 0 and wynik.stdout.strip() == "atrapa", wynik.stderr
    # telefon.json sprzed pola `dom` i proces z HOME pod <dane>: bez zgadywania (nie wpisujemy domu floty)
    telefon.zapisz_stan(inst.u, {k: v for k, v in telefon.stan_telefonu(inst.u).items() if k != "dom"})
    assert telefon.DOM not in telefon.klucze_profili(inst.u)["jarvo"][telefon.KLUCZ].get("env", {})


def test_on_bez_serwera_albo_sdk_niczego_nie_zmienia(inst, capsys):
    bez_sdk = atrapy.program(inst.tmp / "stary", "python", "import sys\nsys.stderr.write(\"No module named 'mcp'\\n\")\n"
                                                           "sys.exit(1)\n")
    sdk1 = atrapy.program(inst.tmp / "sdk1", "python", 'print("1.9.4")\n')
    assert jarvo(inst, "on", "--phoneuse", str(inst.tmp / "nie-ma"), "--python", str(inst.python)) == 1
    assert "phone_mcp.py" in capsys.readouterr().err
    for py in (bez_sdk, sdk1, inst.tmp / "brak" / "python"):
        assert jarvo(inst, "on", "--phoneuse", str(inst.phoneuse), "--python", str(py)) == 1
        assert "mcp_setup.py" in capsys.readouterr().err                 # rada: venv z SDK od PHONEUSE
    assert wlacz(inst, "--telefon", "zly;nazwa") == 2
    assert not (inst.u.stan / telefon.STAN).exists() and inst.restarty == []
    assert all(wpis(inst, a) is None for a in PROFILE)


def test_karta_w_toku_na_innej_tablicy_wstrzymuje_restart(inst, capsys):
    kanban(inst.u.dane / "kanban.db", [("t_1", "Stara", "jarvo-web", "done")])
    kanban(inst.u.dane / "kanban" / "boards" / "klient" / "kanban.db", [("t_2", "Formularz", "jarvo", "running")])
    assert wlacz(inst) == 0
    out = capsys.readouterr().out
    assert inst.restarty == [] and "Formularz" in out and "jarvo serwis --restart brama" in out
    assert wpis(inst, "jarvo")["command"] == str(inst.python)  # config i tak zmieniony: zadziała po restarcie


def test_off_wylacza_wpis_a_bez_wpisu_nic_nie_dopisuje(inst):
    assert jarvo(inst, "off") == 0                                      # nigdy nie włączony: profile bez śladu phone
    assert all(wpis(inst, a) is None for a in PROFILE) and inst.restarty == []
    assert wlacz(inst) == 0 and inst.restarty == [1]
    assert jarvo(inst, "off") == 0
    assert telefon.stan_telefonu(inst.u)["wlaczony"] is False and telefon.klucze_profili(inst.u) == {}
    assert all(wpis(inst, a)["enabled"] is False for a in PROFILE) and inst.restarty == [1, 1]


@pytest.mark.parametrize("zmienna", ["HERMES_KANBAN_TASK", "HERMES_CRON_SESSION", "JARVO_DATA_DIR"])
def test_on_i_off_tylko_wlasciciel(inst, monkeypatch, capsys, zmienna):
    monkeypatch.setenv(zmienna, "1")
    assert wlacz(inst) == 1 and jarvo(inst, "off") == 1
    assert capsys.readouterr().err.count("tylko właściciel") == 2
    assert not (inst.u.stan / telefon.STAN).exists() and inst.restarty == []
    assert jarvo(inst, "status") == 0                                    # podgląd może każdy


def test_doctor_widzi_zniknieta_instalacje_phoneuse(inst):
    assert [w["stan"] for w in telefon.sprawdzenia(inst.u)] == ["ok"]   # wyłączony: opcjonalny
    assert wlacz(inst) == 0
    assert [w["stan"] for w in telefon.sprawdzenia(inst.u)] == ["ok"]
    (inst.phoneuse / "tools" / "phone_mcp.py").unlink()
    w = telefon.sprawdzenia(inst.u)[0]
    assert w["stan"] == "uwaga" and "phone_mcp.py" in w["opis"]


BIZNES = "jarvo-sklep"


def profil_biznesowy(inst) -> None:
    p = inst.u.dane / "profiles" / BIZNES / "config.yaml"
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(CONFIG, encoding="utf-8")


def test_przydzial_daje_agentowi_biznesowemu_jeden_telefon(inst, capsys):
    """Agent biznesowy (docs/MOBILE.md „Telefon agenta biznesowego”): bez przydziału bez serwera phone, z przydziałem
    serwer z PHONEUSE_ONLY (phone_mcp.py: tylko ten telefon); Jarvo dalej wszystkie telefony."""
    profil_biznesowy(inst)
    assert wlacz(inst, "--telefon", "pixel") == 0
    assert wpis(inst, BIZNES) is None and BIZNES not in telefon.klucze_profili(inst.u)   # bez przydziału: nic
    assert jarvo(inst, "przydziel", BIZNES, "fb-telefon") == 0
    w = wpis(inst, BIZNES)
    assert w["env"]["PHONEUSE_ONLY"] == "fb-telefon" and w["env"]["PHONEUSE_PHONE"] == "fb-telefon"
    assert w["command"] == str(inst.python) and w["env"]["ADB"] == str(inst.adb)
    assert "PHONEUSE_ONLY" not in wpis(inst, "jarvo")["env"] and wpis(inst, "jarvo")["env"]["PHONEUSE_PHONE"] == "pixel"
    assert inst.restarty == [1, 1]
    assert jarvo(inst, "przydziel", BIZNES, "fb-telefon") == 0 and inst.restarty == [1, 1]   # to samo: bez restartu
    assert telefon.stan_telefonu(inst.u)["profile"] == {BIZNES: "fb-telefon"}
    # flota.ustawienia_profili (jarvo update) bierze ten sam wpis, tylko dla agentów z listy
    assert telefon.klucze_profili(inst.u, ["jarvo-web"]) == {}
    assert telefon.klucze_profili(inst.u, [BIZNES])[BIZNES][telefon.KLUCZ]["env"]["PHONEUSE_ONLY"] == "fb-telefon"
    capsys.readouterr()
    assert jarvo(inst, "status") == 0
    out = capsys.readouterr().out
    assert f"przydział: {BIZNES} → fb-telefon" in out and "tylko telefon fb-telefon" in out
    assert f"przydziały: {BIZNES} → fb-telefon" in telefon.sprawdzenia(inst.u)[0]["opis"]


def test_przydzial_przed_on_i_po_off(inst):
    profil_biznesowy(inst)
    assert jarvo(inst, "przydziel", BIZNES, "fb") == 0                  # telefon nie włączony: tylko zapis
    assert wpis(inst, BIZNES) is None and telefon.klucze_profili(inst.u) == {} and inst.restarty == []
    assert wlacz(inst) == 0                                              # on dopisuje też przydział
    assert wpis(inst, BIZNES)["env"]["PHONEUSE_ONLY"] == "fb"
    assert jarvo(inst, "off") == 0
    assert wpis(inst, BIZNES)["enabled"] is False and wpis(inst, "jarvo")["enabled"] is False
    assert wlacz(inst) == 0                                              # przydział przeżywa off i on
    assert telefon.stan_telefonu(inst.u)["profile"] == {BIZNES: "fb"}


def test_zabierz_wylacza_serwer_tylko_u_agenta(inst):
    profil_biznesowy(inst)
    assert wlacz(inst) == 0 and jarvo(inst, "przydziel", BIZNES, "fb") == 0
    assert jarvo(inst, "zabierz", BIZNES) == 0
    assert wpis(inst, BIZNES)["enabled"] is False and "enabled" not in wpis(inst, "jarvo")
    assert "profile" not in telefon.stan_telefonu(inst.u) and BIZNES not in telefon.klucze_profili(inst.u)
    restarty = list(inst.restarty)
    assert jarvo(inst, "zabierz", BIZNES) == 0 and inst.restarty == restarty   # drugi raz: nic do zmiany


def test_przydzial_tylko_agent_biznesowy_i_tylko_wlasciciel(inst, monkeypatch, capsys):
    for profil, tel in (("jarvo", "fb"), ("web", "fb"), ("jarvo-X", "fb"), (BIZNES, "zly;telefon")):
        assert jarvo(inst, "przydziel", profil, tel) == 2, profil
    assert jarvo(inst, "zabierz", "jarvo") == 2
    assert not (inst.u.stan / telefon.STAN).exists()
    # ręcznie zepsuty przydział nie daje serwera nikomu
    telefon.zapisz_stan(inst.u, {"profile": {"jarvo": "x", BIZNES: "a b", "jarvo-ok": "fb"}})
    assert telefon.przydzialy(telefon.stan_telefonu(inst.u)) == {"jarvo-ok": "fb"}
    monkeypatch.setenv("HERMES_KANBAN_TASK", "t_1")
    capsys.readouterr()
    assert jarvo(inst, "przydziel", BIZNES, "fb") == 1 and jarvo(inst, "zabierz", "jarvo-ok") == 1
    assert capsys.readouterr().err.count("tylko właściciel") == 2
    assert telefon.przydzialy(telefon.stan_telefonu(inst.u)) == {"jarvo-ok": "fb"}


DUMPSYS = """Accounts: 6
    Account {name=zygmacias@gmail.com, type=com.google}
    Account {name=manadzmajaro@gmail.com, type=com.google}
    Account {name=Reddit for Android, type=com.reddit.account}
    Account {name=Complete-Reveal-1114, type=com.reddit.account}
    Account {name=Meet, type=com.google.android.apps.tachyon}
    Account {name=zygmacias-ctrl, type=com.github.android}
    Account {name=USIM1, type=USIM Account}

  RegisteredServicesCache: 3
    Account {name=zygmacias@gmail.com, type=com.google}
"""

ISUB = {   # dumpsys isub: SIM w gnieździe (Android 13), SIM znana bez gniazda (nowszy format), brak subskrypcji
    "1.": "Subscriptions:\n  {id=1 iccId=8948000000000000001 simSlotIndex=0 carrierId=1658 displayName=CrossMobile "
          "carrierName=CrossMobile nameSource=1}\n2026-11-23T02:15:32.678797 - Active subscription info list "
          "changed. [{id=7 iccId=8948000000000000009 simSlotIndex=0 displayName=Stara carrierName=x}]\n",
    "2.": "  [SubscriptionInfoInternal: id=2 iccId=8948000000000000002 simSlotIndex=-1 carrierId=1 "
          "displayName=FONIA carrierName=Tylko połączenia alarmowe – FONIA nameSource=1]\n",
    "3.": "Subscriptions:\n",
}


def test_spis_telefonow_notatka_z_pomiaru(inst, monkeypatch, capsys):
    """`jarvo telefon spis`: konta z dumpsys account i SIM z dumpsys isub i getprop (adb podstawiony), ręczna część
    notatki zostaje, telefon niedostępny zachowuje swój blok z poprzedniego spisu."""
    telefon.zapisz_stan(inst.u, {"adresy": {"first": "1.1.1.1:5555", "second": "2.2.2.2:5555",
                                            "third": "3.3.3.3:5555"}, "numery": {"first": "+48500100200"}})
    zywe = {"1.1.1.1:5555", "2.2.2.2:5555", "3.3.3.3:5555"}

    def powloka(_adb, adres, polecenie):
        if adres not in zywe:
            return None
        if polecenie == "dumpsys account":
            return DUMPSYS
        if polecenie == "dumpsys isub":
            return ISUB[adres[:2]]
        return "LOADED,ABSENT\nCrossMobile,\nPixel 7\n" if adres.startswith("1.") else "ABSENT\n\nPixel 6\n"
    monkeypatch.setattr(telefon, "_powloka", powloka)

    assert jarvo(inst, "spis", "--json", "--bez-zapisu") == 0
    wyjscie = capsys.readouterr().out
    pomiar = json.loads(wyjscie)
    notatka = inst.u.dane / "jarvo" / "knowledge" / "fleet" / "telefony.md"
    assert not notatka.exists() and "8948" not in wyjscie                 # iccId nigdy w wyniku
    first, second, third = pomiar
    assert first["google"] == ["zygmacias@gmail.com", "manadzmajaro@gmail.com"]
    assert first["aplikacje"] == [{"usluga": "Reddit", "login": "Complete-Reveal-1114"},
                                  {"usluga": "GitHub", "login": "zygmacias-ctrl"}]
    assert (first["sim"], first["numer"], first["model"]) == ("SIM CrossMobile", "+48500100200", "Pixel 7")
    assert second["sim"] == "SIM niewidoczna dla telefonu (sprawdź SIM w gnieździe)" and "FONIA" not in wyjscie
    assert (third["sim"], third["numer"]) == (None, None)

    assert jarvo(inst, "spis") == 0
    tekst = notatka.read_text(encoding="utf-8")
    assert tekst.startswith("---\ntyp: fakt") and "numer do SMS tylko z tego spisu" in tekst
    assert "- SIM CrossMobile\n" in tekst and "- bez SIM\n" in tekst and "numer nieustalony" in tekst
    assert "- SIM niewidoczna dla telefonu (sprawdź SIM w gnieździe)" in tekst and "FONIA" not in tekst
    assert "- konta w aplikacjach: Reddit: Complete-Reveal-1114; GitHub: zygmacias-ctrl" in tekst
    notatka.write_text(tekst + "- Allegro, sklep@x.pl, first, 2026-11-26\n", encoding="utf-8")

    zywe.discard("2.2.2.2:5555")
    assert jarvo(inst, "spis") == 0
    nowy = notatka.read_text(encoding="utf-8")
    assert "- Allegro, sklep@x.pl, first, 2026-11-26\n" in nowy and "## Konta założone w serwisach" in nowy
    blok_second = nowy.split("### second", 1)[1].split(telefon.KONIEC_SPISU, 1)[0]
    assert "- adres adb: 2.2.2.2:5555" in blok_second and "- model: Pixel 6" in blok_second
    assert blok_second.count("nie odpowiada, dane z poprzedniego spisu") == 1
    assert jarvo(inst, "spis") == 0                                     # druga próba: nadal jedna linia
    assert notatka.read_text(encoding="utf-8").count("nie odpowiada") == 1

    monkeypatch.setenv("JARVO_JEZYK", "en")                             # na ekranie po angielsku, notatka po polsku
    capsys.readouterr()
    assert jarvo(inst, "spis") == 0
    wydruk = capsys.readouterr().out
    assert "- Google accounts: zygmacias@gmail.com" in wydruk and "not answering, data from the previous list" in wydruk
    assert not POLSKIE.findall(wydruk.replace(str(inst.tmp), ""))
    assert notatka.read_text(encoding="utf-8").split("### second")[1] == nowy.split("### second")[1]
