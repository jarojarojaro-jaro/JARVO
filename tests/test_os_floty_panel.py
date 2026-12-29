"""Oś floty i błędy pracy w działającym panelu (silnik, trasy i strumień jak w test_centrum_silnik.py): przestawienie
rozmówcy nie gubi cudzych podagentów i stanu, powód błędu wysyłki i sesji omp jest też po angielsku, a runda silnika
zapisuje obraz „teraz” z podagentem."""
from __future__ import annotations

import json
import time

import pytest
import test_centrum_silnik as CS
from conftest import load_script
from test_centrum_silnik import P, SESJA_OP, czekaj

OS = load_script("hq/plugin/os_floty.py", "jarvo_hq_os_floty")
OBR = load_script("hq/plugin/flota_obraz.py", "jarvo_test_panel_obraz")


@pytest.fixture
def c(tmp_path, monkeypatch):
    monkeypatch.setattr(CS.M, "podagenci_omp", load_script("hq/plugin/podagenci_omp.py", "jarvo_test_panel_podagenci"),
                        raising=False)
    swiat = CS.Centrum(tmp_path, monkeypatch)
    yield swiat
    swiat.zamknij()


def _podagent(c, nazwa="Render"):
    sesje = c.home.parent / "op" / "sesje"
    iso = time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime())
    (sesje / f"1_{SESJA_OP}.jsonl").write_text(json.dumps({"type": "session", "id": SESJA_OP, "timestamp": iso}) + "\n")
    kat = sesje / f"1_{SESJA_OP}"
    kat.mkdir()
    (kat / f"{nazwa}.jsonl").write_text("".join(json.dumps(x) + "\n" for x in (
        {"type": "session", "id": "x", "timestamp": iso}, {"type": "model_change", "model": "anthropic/claude-opus-5-6"},
        {"type": "message", "message": {"role": "user", "content": "Zrób film"}, "timestamp": iso})), encoding="utf-8")
    return czekaj(lambda: c.rozmowcy()["s:op"].get("podagenci"), opis="podagent na liście")


def test_przestawienie_rozmowcy_nie_gubi_podagentow_i_stanu(c):
    _podagent(c)
    przed = c.rozmowcy()
    c.sil.db.zmien_rozmowce("s:op", stan="pracuje")
    assert c.k.patch(f"{P}/rozmowcy/f:jarvo", json={"kolejnosc": 50}).status_code == 200
    lista = {r["klucz"]: r for r in c.ramki("rozmowcy.lista")[-1]["rozmowcy"]}
    assert lista["f:jarvo"]["kolejnosc"] == 50 and set(lista) == set(przed)
    assert [p["nazwa"] for p in lista["s:op"]["podagenci"]] == ["Render"]
    assert lista["s:op"]["podagenci_at"] == przed["s:op"]["podagenci_at"]          # nowsze zdarzenie dalej wygrywa
    assert lista["s:op"]["stan"] == "pracuje"


def test_powod_bledu_wysylki_i_sesji_ma_angielskie_zdanie(c):
    (c.home / "profiles" / "jarvo" / ".env").write_text("API_SERVER_KEY=zly\n", encoding="utf-8")
    plik = c.jarvo / "konfig" / "sesje.json"
    d = json.loads(plik.read_text(encoding="utf-8"))
    d["op"]["panel"]["sesja"] = ""
    plik.write_text(json.dumps(d), encoding="utf-8")
    b = c.do_stanu(c.wyslij("s:op", "zrób")["przebiegi"][0]["id"], "blad")["blad"]
    assert (b["komunikat"], b["komunikat_en"]) == ("Rozmówca jest niedostępny (brak sesji).",
                                                 "This contact is unavailable (no session).")
    b = c.do_stanu(c.wyslij("f:jarvo", "zrób")["przebiegi"][0]["id"], "blad")["blad"]
    assert (b["komunikat"], b["komunikat_en"]) == ("Brakuje klucza profilu tego agenta albo jest zły.",
                                                 "The profile key of this agent is missing or wrong.")


def test_silnik_sklada_obraz_z_podagentem(c, monkeypatch):
    api = load_script("hq/plugin/plugin_api.py", "jarvo_test_os_panel_api")
    monkeypatch.setattr(api, "_silnik", lambda: c.sil)
    assert api._prace_sesji("nieznana") is None          # czujnik jeszcze nie patrzył: to nie jest pusta lista
    _podagent(c)
    state = c.jarvo / "state"
    z = OS.Zbieracz(state / "os-floty.db", dane=c.home, rozmowy_db=state / "rozmowy.db", kanban_db=c.home / "kanban.db",
                    raporty_db=state / "raporty.db", telefony=c.home / "brak.json", omp=c.sil.rozmowcy.omp)
    z.obraz = OBR.Teraz(c.jarvo, profile=c.home / "profiles", log=c.logi.append)
    z.zrodlo_prac = api._prace_sesji
    c.sil.os_floty = z                         # runda idzie w pętli silnika, a zmiany w strumieniu

    def praca():
        d = OBR._obok("flota_miejsce").czytaj(state / "flota-teraz.json")
        return next((p for p in d.get("prace", ()) if p["id"] == "s:op/Render"), None)
    p = czekaj(praca, opis="podagent w obrazie")
    assert (p["model"], p["rodzic"], p["stan"]) == ("anthropic/claude-opus-5-6", "s:op", "pracuje")
    w = czekaj(lambda: [w for d in c.ramki("flota.os") for w in d["zadania"] if w["id"].startswith("a:op:Render:")],
               opis="wpis podagenta w strumieniu")
    assert (w[0]["rodzaj"], w[0]["stan"]) == ("podagent", "w_toku") and "model:anthropic/claude-opus-5-6" in w[0]["zasoby"]
    c.sil.os_floty = None
    time.sleep(0.3)
    z.zamknij()
