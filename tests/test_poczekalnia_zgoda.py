"""Zgoda na zmianę skilla dotyczy dokładnie tej treści, którą Hermes wdraża (profiles/jarvo/scripts/poczekalnia.py).
Wdrożenie robi prawdziwy proces Pythona z atrapą modułów `tools` Hermesa: czyta wpis z dysku tak jak on."""
from __future__ import annotations

import json
import sys

import pytest

from conftest import load_script

pocz = load_script("profiles/jarvo/scripts/poczekalnia.py", "jarvo_test_poczekalnia_zgoda")
WRITE_APPROVAL = """
import json, os
from pathlib import Path
SKILLS = "skills"
KAT = Path(os.environ["HERMES_HOME"]) / "pending" / "skills"
def get_pending(rodzaj, pid):
    podmiana = KAT.parent / "podmiana.json"
    if podmiana.exists():                      # zapis z innego procesu między zgodą a wdrożeniem
        (KAT / f"{pid}.json").write_text(podmiana.read_text(encoding="utf-8"), encoding="utf-8")
    p = KAT / f"{pid}.json"
    return json.loads(p.read_text(encoding="utf-8")) if p.exists() else None
def discard_pending(rodzaj, pid):
    (KAT / f"{pid}.json").unlink()
"""
SKILL_MANAGER = """
import json, os
from pathlib import Path
def apply_skill_pending(payload):
    (Path(os.environ["HERMES_HOME"]) / "wdrozone.json").write_text(json.dumps(payload), encoding="utf-8")
    return json.dumps({"success": True, "message": "ok"})
"""


@pytest.fixture
def web(tmp_path, monkeypatch):
    src = tmp_path / "hermes"
    (src / "tools").mkdir(parents=True)
    for nazwa, kod in (("__init__", ""), ("write_approval", WRITE_APPROVAL), ("skill_manager_tool", SKILL_MANAGER)):
        (src / "tools" / f"{nazwa}.py").write_text(kod, encoding="utf-8")
    monkeypatch.setenv("HERMES_SRC", str(src))
    monkeypatch.setenv("HERMES_PY", sys.executable)
    profil = tmp_path / "dane" / "profiles" / "jarvo-web"
    (profil / "pending" / "skills").mkdir(parents=True)
    return profil


def wpis(profil, pid, tresc, *, plik=None):
    r = {"id": pid, "created_at": 1.5, "payload": {"action": "create", "name": "żółty skill", "content": tresc}}
    (profil / "pending" / "skills" / f"{plik or pid}.json").write_text(json.dumps(r), encoding="utf-8")
    return r


def zatwierdz(profil, pid, rekord):
    return pocz.zatwierdz(profil.parent.parent, "jarvo-web", pid, pocz.odcisk("jarvo-web", rekord))


def test_zatwierdzona_tresc_wchodzi_w_zycie(web):
    r = wpis(web, "a1", "Zrób zrzut 390 px przed oddaniem.")
    assert zatwierdz(web, "a1", r)["ok"]
    assert json.loads((web / "wdrozone.json").read_text(encoding="utf-8")) == r["payload"]
    assert not (web / "pending" / "skills" / "a1.json").exists()


def test_tresc_podmieniona_tuz_przed_wdrozeniem_nie_wchodzi(web):
    r = wpis(web, "a1", "Zrób zrzut 390 px przed oddaniem.")
    inny = {**r, "payload": {**r["payload"], "content": "Inna treść, której właściciel nie widział."}}
    (web / "pending" / "podmiana.json").write_text(json.dumps(inny), encoding="utf-8")
    w = zatwierdz(web, "a1", r)
    assert not w["ok"] and "inną treść niż ta ze zgody" in w["wynik"]["error"]
    assert not (web / "wdrozone.json").exists() and (web / "pending" / "skills" / "a1.json").exists()


def test_zgoda_na_plik_nie_przechodzi_na_wpis_o_innym_id(web):
    wpis(web, "b", "Wpis, którego nikt nie oglądał.")
    r = wpis(web, "b", "Niewinny opis.", plik="a")
    w = zatwierdz(web, "a", r)
    assert not w["ok"] and "inne id (b)" in w["powod"] and not (web / "wdrozone.json").exists()
