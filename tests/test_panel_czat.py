"""Rozmowa i panel: opisy zatrzymanych i urwanych tur z prawem do „Ponów” na osi (scalanie.ponowienia_strony,
rozmowy.do_ponowienia), wynik komendy sprzed kursora, agent wolny tu, a pracujący w innej rozmowie, oraz testy modułów
panelu w node (tests/js/hq_czat.test.cjs)."""
from __future__ import annotations

import json
import os
import shutil
import sqlite3
import subprocess
from contextlib import closing
from pathlib import Path

import pytest

from conftest import load_script

pytest.importorskip("fastapi")

import test_silnik_rozmow as T  # noqa: E402

P = T.P
rz = load_script("hq/plugin/rozmowy.py", "jarvo_test_panel_rozmowy")
sc = load_script("hq/plugin/scalanie.py", "jarvo_test_panel_scalanie")
NODE = shutil.which("node")


@pytest.mark.skipif(not NODE, reason="brak node")
def test_moduly_rozmowy_w_node():
    r = subprocess.run([NODE, str(Path(__file__).with_name("js") / "hq_czat.test.cjs")], capture_output=True, text=True,
                       timeout=120, env={**os.environ, "TZ": "Europe/Warsaw"})
    assert r.returncode == 0 and r.stdout.startswith("ok "), r.stderr[-6000:] + r.stdout


# ------------------------------------------------------------------------------------------------ „Ponów”
RESTART = {"kod": "przerwana_restartem", "komunikat": "Przerwane", "komunikat_en": "Interrupted"}


@pytest.fixture
def db(tmp_path):
    d = rz.Rozmowy(tmp_path / "rozmowy.db", zegar=lambda: 1000.0)
    d.migruj()
    yield d
    d.zamknij()


class Tury:
    """Przebiegi jednego wątku w kolejności dodania (czas rośnie o sekundę)."""

    def __init__(self, db):
        self.db, self.wid, self.nr = db, db.utworz_watek(tytul="A")["id"], 0

    def __call__(self, stan, *, agent="jarvo", **kw):
        self.nr += 1
        w = self.db.dodaj_wpis(self.wid, rodzaj="wlasciciel", tekst=f"prośba {self.nr}")
        p = {"payload": {"prosba": "x"}, "wpis_id": w["id"], "utworzony_at": 100.0 + self.nr, "rola": "rozmowa", **kw}
        return self.db.dodaj_przebieg(watek_id=self.wid, agent=agent, stan=stan, **p)["id"]


@pytest.fixture
def tury(db):
    return Tury(db)


@pytest.mark.parametrize("stan,blad", [("zatrzymane", None), ("przerwane", None), ("zgubione", None), ("przerwane", RESTART)])
def test_ponow_przy_ostatniej_pracy_agenta(tury, stan, blad):
    a = tury(stan, blad=blad)
    assert tury.db.do_ponowienia(tury.wid) == {a}
    tury("gotowe", agent="jarvo-web")                                   # inny agent nie odbiera
    tury("anulowane")                                                   # ani wiadomość, której właściciel nie wysłał
    tury("wlaczony")                                                    # ani włączona do tej samej tury
    tury("dopisany", dopisany_do=a)
    assert tury.db.do_ponowienia(tury.wid) == {a} == {p["id"] for p in tury.db.przebiegi_do_ponowienia(tury.wid)}
    tury("gotowe")
    assert tury.db.do_ponowienia(tury.wid) == set() == set(tury.db.przebiegi_do_ponowienia(tury.wid))
    assert tury.db.do_ponowienia(tury.wid, a) == set()


def test_ponow_tylko_dla_prosby_ktora_mozna_powtorzyc(tury):
    tury("zatrzymane", payload={})                                      # treść już wyczyszczona
    tury("zatrzymane", agent="s:kernel", wpis_id=None, zrodlo="system", lancuch_id="tura:abc")   # tura z terminala
    tury("zatrzymane", agent="jarvo-web", rola="nadzor", zrodlo="nadzor")
    assert tury.db.do_ponowienia(tury.wid) == set()


def test_nieudana_tura_traci_ponow_po_kazdej_pozniejszej_pracy(tury):
    a = tury("blad", blad={"kod": "model"})
    assert [p["id"] for p in tury.db.przebiegi_do_ponowienia(tury.wid)] == [a]
    tury("wlaczony")
    assert tury.db.przebiegi_do_ponowienia(tury.wid) == []


def _strona(db, wid, pozycje):
    return sc.ponowienia_strony(db, wid, {"pozycje": pozycje},
                                lambda p: {"id": p["id"], "stan": p["stan"], "mozna_ponowic": p["id"] in db.do_ponowienia(wid, p["id"])})


def test_os_opisuje_zatrzymana_i_urwana_ture_takze_po_nastepnej_wiadomosci(tury):
    db, wid = tury.db, tury.wid
    stop, urwana = tury("zatrzymane"), tury("przerwane", blad=RESTART)
    limit = tury("przerwane", blad={"kod": "limit_modelu"})
    wpisy = [{"id": p["wpis_id"], "rodzaj": "wlasciciel", "przebieg_id": None} for p in db.przebiegi_watku(wid)]
    blad = lambda pid: {"id": f"b{pid}", "rodzaj": "blad_tury", "przebieg_id": pid, "tekst": "This turn did not complete."}   # noqa: E731
    # Hermes nie zapisał wiersza błędu: tura i tak jest na osi; urwana z innym powodem ma własną kartę błędu
    s = _strona(db, wid, list(wpisy))
    assert [(p["id"], p["stan"], p["mozna_ponowic"]) for p in s["zatrzymane"]] == [
        (stop, "zatrzymane", False), (urwana, "przerwane", False)]
    assert s["ponowione"] == [] and s["do_ponowienia"] == [limit]       # najnowsza: jej karta błędu ma „Ponów”
    # zapisał: wiersz dostaje opis zamiast ogólnego „odpowiedź się urwała”
    s = _strona(db, wid, [*wpisy, blad(stop), blad(urwana), blad(limit)])
    a, b, c = s["pozycje"][-3:]
    assert "zatrzymane" not in s and a["zatrzymany"]["id"] == stop
    assert (b["stan"], b["blad"]["kod"], b["mozna_ponowic"]) == ("przerwane", "przerwana_restartem", False)
    assert "stan" not in c and "blad" not in c


def test_ponowiona_tura_znika_z_osi_a_anulowane_ponowienie_ja_oddaje(tury):
    db, wid = tury.db, tury.wid
    a = tury("zatrzymane")
    wpis = {"id": db.przebieg(a)["wpis_id"], "rodzaj": "wlasciciel"}
    strona = lambda: _strona(db, wid, [dict(wpis), {"id": "b", "rodzaj": "blad_tury", "przebieg_id": a}])      # noqa: E731
    assert strona()["pozycje"][1]["zatrzymany"]["mozna_ponowic"] is True and strona()["do_ponowienia"] == [a]
    q = tury("pracuje", ponowienie_z=a)
    s = strona()
    assert [x["id"] for x in s["pozycje"]] == [wpis["id"]] and "zatrzymane" not in s
    assert s["ponowione"] == []                                         # trwające ponowienie można jeszcze anulować
    db.zmien_przebieg(q, stan="gotowe")
    assert strona()["ponowione"] == [a]
    db.zmien_przebieg(q, stan="anulowane")
    s = strona()
    assert (s["ponowione"], s["do_ponowienia"], s["pozycje"][1]["zatrzymany"]["id"]) == ([], [a], a)


def test_wynik_komendy_zapisany_po_kursorze_wraca_do_tego_kto_zna_ja_jako_trwajaca(db):
    wid = db.utworz_watek(tytul="A")["id"]
    db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst="a", at=1.0)
    kom = db.dodaj_wpis(wid, rodzaj="system", tekst="", dane={"typ": "komenda", "komenda": "compact", "trwa": True}, at=2.0)
    os_ = lambda **kw: sc.os_watku(db, None, wid, **kw)                                             # noqa: E731
    po = os_()["po"]
    assert os_(po=po, trwa=[kom["seq"]])["pozycje"] == []               # dalej trwa
    db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst="b", at=3.0)
    db.zmien_dane_wpisu(kom["id"], {"typ": "komenda", "komenda": "compact", "ok": True})
    assert [x["tekst"] for x in os_(po=po)["pozycje"]] == ["b"]
    s = os_(po=po, trwa=[kom["seq"], 99])
    assert [x["id"] for x in s["pozycje"]][0] == kom["id"] and s["pozycje"][1]["tekst"] == "b"
    assert os_(po=s["po"])["pozycje"] == []


def test_w_ilu_innych_rozmowach_agent_pracuje(db):
    stany = ("wysylanie", "przyjety", "pracuje", "czeka_na_ture", "zatrzymywanie")
    a, b = Tury(db), Tury(db)
    a("pracuje")
    a("pracuje")
    b("przyjety")
    b("pracuje", agent="jarvo-web")
    Tury(db)("kolejka")                                                 # czeka: to jeszcze nie praca
    Tury(db)("pracuje", rola="nadzor", zrodlo="nadzor")
    Tury(db)("gotowe")
    assert (db.rozmowy_w_pracy("jarvo", stany), db.rozmowy_w_pracy("jarvo-web", stany)) == (2, 1)


# ------------------------------------------------------------------------------------------------ cała droga przez trasę
@pytest.fixture
def swiat(tmp_path):
    s = T.Swiat(tmp_path)
    yield s
    s.zamknij()


def test_trasa_osi_niesie_opis_urwanej_tury_i_ponow_dziala_raz(swiat):
    out = swiat.nowy("@teste2ea zrób raport")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    swiat.do_stanu(pid, "gotowe")
    with closing(sqlite3.connect(swiat.sil.sciezka_db)) as c, c:        # brama padła w trakcie: tak zapisuje to silnik
        c.execute("UPDATE przebiegi SET stan = 'przerwane', blad = ? WHERE id = ?", (json.dumps(RESTART), pid))
    os_ = lambda: swiat.k.get(f"{P}/rozmowy/{wid}/os", params={"trwa": "3,x,-1"}).json()             # noqa: E731
    s = os_()
    (p,) = s["zatrzymane"]
    assert (p["id"], p["mozna_ponowic"], p["blad"]["kod"], s["do_ponowienia"]) == (pid, True, "przerwana_restartem", [pid])
    r = swiat.k.post(f"{P}/przebiegi/{pid}/ponow")
    assert r.status_code == 202, r.text
    nowy = r.json()["przebieg"]["id"]
    swiat.do_stanu(nowy, "gotowe")
    s = os_()
    assert (s.get("zatrzymane"), s["ponowione"], s["do_ponowienia"]) == (None, [pid], [])
