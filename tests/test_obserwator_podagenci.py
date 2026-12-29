"""Budzenie agenta, gdy jego podagenci w tle skończyli (hq/plugin/obserwator.py `_podagenci`). 24.11 Jarvo dał
pracę 3 podagentom `delegate_task` z czatu panelu i skończył turę; Hermes przez api_server zapisuje wynik
podagentów bez budzenia modelu, więc Jarvo nie wrócił z raportem, a właściciel nie widział pracy."""
from __future__ import annotations

import asyncio
import contextlib
import json
import sqlite3

from types import SimpleNamespace

import pytest

from conftest import load_script

obserwator = load_script("hq/plugin/obserwator.py", "jarvo_test_podagenci_obserwator")


class Db:
    def __init__(self, przebiegi):
        self.przebiegi = przebiegi
        self.wpisy = []

    def przebiegi_z_podagentami(self, od):
        return [p for p in self.przebiegi if p.get("kroki")]

    def przebiegi_watku(self, wid):
        return [p for p in self.przebiegi if p["watek_id"] == wid]

    def zapis_wysylki(self):
        return contextlib.nullcontext()

    def dodaj_wpis(self, wid, **pola):
        w = {"id": f"e{len(self.wpisy)}", "watek_id": wid, **pola}
        self.wpisy.append(w)
        return w


class Rejestr:
    def __init__(self):
        self.zlecone = []

    def zlec(self, **pola):
        pola.pop("po_zapisie").append(pola)
        return pola

    def oglos_zlecenia(self, wid, nowe):
        self.zlecone.extend(nowe)


def _manifest(home, did, stany):
    k = home / "profiles" / "jarvo" / "cache" / "delegation" / "live" / did
    k.mkdir(parents=True, exist_ok=True)
    (k / "manifest.json").write_text(json.dumps({"delegation_id": did, "tasks": [
        {"index": i, "goal": f"Paczka {i + 4}", "status": s} for i, s in enumerate(stany)]}), encoding="utf-8")
    return k


def _obserwator(tmp_path, przebiegi):
    db, rej = Db(przebiegi), Rejestr()
    hub = SimpleNamespace(nadaj=lambda *a, **k: None)
    o = obserwator.Obserwator(db=db, czytnik=None, rejestr=rej, hub=hub, agenci=None, home=tmp_path,
                              jarvo_dir=tmp_path / "jarvo")
    return o, db, rej


@pytest.mark.parametrize("stan,stop", [("zatrzymane", False), ("anulowane", False), ("przerwane", True)])
def test_stop_nie_budzi_po_zakonczeniu_delegacji(tmp_path, stan, stop):
    _manifest(tmp_path, "deleg_123456", ["completed"])
    o, db, rej = _obserwator(tmp_path, [{"stan": stan, "stop_lokalny": stop, "agent": "jarvo",
                                        "watek_id": "w1", "id": "p1", "kroki": ["deleg_123456"]}])
    asyncio.run(o._podagenci(100))
    assert not db.wpisy and not rej.zlecone


@pytest.mark.parametrize("przerwane", [False, True])
def test_zakonczona_delegacja_nie_budzi_usuwanej_proby(tmp_path, przerwane):
    rz = load_script("hq/plugin/rozmowy.py", "test_budzenie_db")
    db = rz.Rozmowy(tmp_path / "rozmowy.db")
    try:
        db.migruj()
        wid = db.utworz_watek(probna=True)["id"]
        db.dodaj_przebieg(watek_id=wid, agent="jarvo", stan="gotowe", zakonczony_at=90.0,
                          lancuch_id="l1", kroki=["deleg_123456"])
        _manifest(tmp_path, "deleg_123456", ["completed"])
        o, _, rej = _obserwator(tmp_path, [])
        o.db = db
        db.usun(wid)
        if przerwane:
            db.ustaw_meta(rz.proba.META + wid, '{"sesje": [], "karty": []}')
            db.przywroc(wid)
        asyncio.run(o._podagenci(100))
        assert not db.wpisy(wid) and not rej.zlecone
    finally:
        db.zamknij()


def test_awaria_zapisu_budzenia_i_restart_obserwatora(tmp_path, monkeypatch):
    rz = load_script("hq/plugin/rozmowy.py", "test_budzenie_db")
    pr = load_script("hq/plugin/przebiegi.py", "test_budzenie_przebiegi")
    db = rz.Rozmowy(tmp_path / "rozmowy.db")
    try:
        db.migruj()
        wid = db.utworz_watek()["id"]
        db.dodaj_przebieg(watek_id=wid, agent="jarvo", stan="gotowe", zakonczony_at=90.0,
                          lancuch_id="l1", kroki=["deleg_123456", "deleg_654321"])
        for did in ("deleg_123456", "deleg_654321"):
            _manifest(tmp_path, did, ["completed"])
        hub = SimpleNamespace(nadaj=lambda *a, **k: None)
        rej = pr.Rejestr(db, None, hub, czytnik=None, agenci=None, kontekst=None, scalanie=None,
                         cialo=None, cialo_sha=None, blad_bramy=Exception)

        def nowy():
            return obserwator.Obserwator(db=db, czytnik=None, rejestr=rej, hub=hub, agenci=None,
                                         home=tmp_path, jarvo_dir=tmp_path / "jarvo")

        def awaria(**kw):
            raise sqlite3.OperationalError("disk full")

        o = nowy()
        with monkeypatch.context() as m:
            m.setattr(db, "dodaj_przebieg", awaria)
            with pytest.raises(sqlite3.OperationalError):
                asyncio.run(o._podagenci(100))
        assert not db.wpisy(wid)
        asyncio.run(o._podagenci(200))
        asyncio.run(nowy()._podagenci(300))
        wpisy = {w["id"]: w["dane"]["delegacja"] for w in db.wpisy(wid)}
        prace = db.przebiegi_aktywne()
        assert len(wpisy) == len(prace) == 2
        assert {wpisy[p["wpis_id"]] for p in prace} == {"deleg_123456", "deleg_654321"}
        assert all(wpisy[p["wpis_id"]] in p["payload"]["prosba"] for p in prace)
    finally:
        db.zamknij()


def test_podagenci_budza_agenta_raz_po_koncu_wszystkich(tmp_path):
    tura = {"id": "r1", "watek_id": "w1", "agent": "jarvo", "utworzony_at": 1.0, "lancuch_id": "l1",
            "kroki": [{"narzedzie": "delegate_task", "podglad": "{\"delegation_id\": \"deleg_83f69bbe\"}"}]}
    o, db, rej = _obserwator(tmp_path, [tura])
    _manifest(tmp_path, "deleg_83f69bbe", ["completed", "running", "completed"])
    asyncio.run(o._podagenci(100.0))
    assert rej.zlecone == []                                     # jeden jeszcze pracuje

    _manifest(tmp_path, "deleg_83f69bbe", ["completed", "completed", "failed"])
    asyncio.run(o._podagenci(200.0))
    assert len(rej.zlecone) == 1
    z = rej.zlecone[0]
    assert z["agent"] == "jarvo" and z["watek_id"] == "w1" and z["zrodlo"] == "system" and z["lancuch_id"] == "l1"
    assert z["prosba"].startswith("[podagenci] Delegacja deleg_83f69bbe: 3 z 3 skończonych.") and "Paczka 5" in z["prosba"]
    assert db.wpisy[0]["dane"]["typ"] == "podagenci" and z["wpis_id"] == db.wpisy[0]["id"]

    asyncio.run(o._podagenci(300.0))
    assert len(rej.zlecone) == 1                                 # bez drugiego budzenia


def test_podagenci_nie_budza_gdy_agent_juz_pracowal_po_ich_koncu(tmp_path):
    k = _manifest(tmp_path, "deleg_1a2b3c4d", ["completed"])
    mtime = (k / "manifest.json").stat().st_mtime
    tura = {"id": "r1", "watek_id": "w1", "agent": "jarvo", "utworzony_at": 1.0,
            "kroki": [{"narzedzie": "delegate_task", "podglad": "deleg_1a2b3c4d"}]}
    pozniej = {"id": "r2", "watek_id": "w1", "agent": "jarvo", "utworzony_at": mtime + 5, "kroki": []}
    o, db, rej = _obserwator(tmp_path, [tura, pozniej])
    asyncio.run(o._podagenci(100.0))
    assert rej.zlecone == [] and db.wpisy == []


def test_restart_bramy_konczy_podagentow_bez_konca_w_manifescie_i_budzi_agenta(tmp_path):
    """24.11 13:22: wgranie zrestartowało bramę w trakcie pracy trzech podagentów; Hermes nie dopisał końca do
    manifestu, panel pokazywał „0 z 3 gotowe” bez końca, a Jarvo nie wiedział, że praca stoi."""
    import os
    k = _manifest(tmp_path, "deleg_494badc9", ["running", "running", "running"])
    (k / "task-0.log").write_text("13:22:44 tool     | -> vision_analyze(...)\n", encoding="utf-8")
    (k / "task-1.log").write_text("13:22:49 final    | status=interrupted duration=415.95s summary: …\n", encoding="utf-8")
    for p in k.iterdir():
        os.utime(p, (1000.0, 1000.0))
    tura = {"id": "r1", "watek_id": "w1", "agent": "jarvo", "utworzony_at": 1.0,
            "kroki": [{"narzedzie": "delegate_task", "podglad": "deleg_494badc9"}]}
    o, db, rej = _obserwator(tmp_path, [tura])

    (tmp_path / "gateway.pid").write_text("1", encoding="utf-8")
    os.utime(tmp_path / "gateway.pid", (900.0, 900.0))           # brama sprzed ostatniego zapisu: praca trwa
    d = obserwator.stan_delegacji(k)
    assert [z["stan"] for z in d["zadania"]] == ["running", "interrupted", "running"] and not d["koniec"]
    asyncio.run(o._podagenci(100.0))
    assert rej.zlecone == []

    os.utime(tmp_path / "gateway.pid", (1100.0, 1100.0))         # brama wstała po ostatnim zapisie
    d = obserwator.stan_delegacji(k)
    assert [z["stan"] for z in d["zadania"]] == ["interrupted"] * 3 and d["koniec"] and d["przerwana"]
    asyncio.run(o._podagenci(200.0))
    assert len(rej.zlecone) == 1 and "Restart bramy przerwał" in rej.zlecone[0]["prosba"]
    assert db.wpisy[0]["tekst"] == "Podagenci przerwani restartem: 3 z 3 skończonych"


def test_po_podmianie_logu_nie_zostaje_wynik_poprzedniej_pracy(tmp_path):
    p = tmp_path / "task-1.log"
    p.write_text("11:00:00 final | status=completed duration=4s summary: poprzedni\n")
    assert obserwator.postep_podagenta(p)["wynik"] == "poprzedni"
    nowy = tmp_path / "nowy.log"
    nowy.write_text("12:00:00 tool | -> read(plik)\n12:00:01 tool | -> write(nowy dokument)\n")
    nowy.replace(p)
    d = obserwator.postep_podagenta(p)
    assert (d["wynik"], d["czas_s"], d["narzedzia"], d["czynnosc"]) == ("", None, 2, "write: nowy dokument")


def test_postep_i_wyrozniki_podagentow_z_dziennika_i_pelnych_celow(tmp_path):
    """12.12 właściciel o liście podagentów: „to jest tragedia”: manifest Hermesa ucina cel do 300 znaków, trzy cele
    Jarva były w nim identyczne, a wiersz nie mówił, co podagent robi. Wiersz dostaje wyróżnik z pełnych celów
    (`jarvo-cele.json` od jarvo-sesje), ostatnią czynność, liczbę narzędzi i błędów, a po końcu wynik i czas."""
    wspolny = "Znajdź jak najwięcej płatnych fellowshipów dla młodych profesjonalistów z terminem do marca. " * 5
    k = _manifest(tmp_path, "deleg_177dbd37", ["running", "completed"])
    dane = json.loads((k / "manifest.json").read_text(encoding="utf-8"))
    for t in dane["tasks"]:
        t["goal"] = wspolny[:300]
    dane["started"] = "2026-12-12 14:57:57"
    (k / "manifest.json").write_text(json.dumps(dane), encoding="utf-8")
    (k / "task-0.log").write_text(
        "=== Hermes subagent live transcript ===\ngoal: x\n========\n"
        "14:57:57 start    | Znajdź\n14:58:03 tool     | -> web_search(On Deck fellowship deadline 2027)\n"
        "14:58:04 result   | web_search ERROR 1.0s: {\"success\": false}\n"
        "14:58:16 tool     | -> browser_exec(https://antler.co/apply)\n14:58:17 resu", encoding="utf-8")
    (k / "task-1.log").write_text(
        "14:57:57 start    | x\n14:58:03 tool     | -> web_search(ETH fellowship)\n"
        "15:05:13 final    | status=completed duration=436.56s summary: **Zrobione:** 9 pozycji, raport FELLOWSHIPS.md\n"
        "15:05:13 final    | end status=completed exit_reason=done\n", encoding="utf-8")
    d = obserwator.stan_delegacji(k, start_bramy=0.0)
    z0, z1 = d["zadania"]
    assert (z0["etykieta"], z1["etykieta"]) == ("", "")                    # bez pełnych celów: identyczne
    assert z0["czynnosc"] == "browser_exec: https://antler.co/apply" and (z0["narzedzia"], z0["bledy"]) == (2, 1)
    assert z0["czas_s"] is None and z0["wynik"] == ""
    assert z1["wynik"] == "Zrobione: 9 pozycji, raport FELLOWSHIPS.md" and z1["czas_s"] == 436.6
    assert d["start"] is not None
    with (k / "task-0.log").open("a", encoding="utf-8") as f:              # dopisana reszta linii: czytane od pozycji
        f.write("lt   | browser_exec ok 1s: {}\n14:59:00 think    | **Porównuję** terminy\n")
    assert obserwator.stan_delegacji(k, start_bramy=0.0)["zadania"][0]["czynnosc"] == "Porównuję terminy"
    (k / "jarvo-cele.json").write_text(json.dumps({"zadania": [
        {"cel": wspolny + "Pierwszy: startupy i VC, Y Combinator, Antler.", "kontekst": "c"},
        {"cel": wspolny + "Drugi: tech i AI, OpenAI Residency, DeepMind.", "kontekst": "c"}]}), encoding="utf-8")
    d = obserwator.stan_delegacji(k, start_bramy=0.0)
    assert [z["etykieta"] for z in d["zadania"]] == ["Pierwszy: startupy i VC, Y Combinator, Antler.",
                                                     "Drugi: tech i AI, OpenAI Residency, DeepMind."]
    assert d["cel_wspolny"].startswith("Znajdź jak najwięcej")
