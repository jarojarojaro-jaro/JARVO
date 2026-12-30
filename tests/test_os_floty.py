"""Oś zadań floty (hq/plugin/os_floty.py, docs/HQ.md „Oś floty”): zbieracz na prawdziwych sqlite w tmp (przebiegi
panelu, kanban, raporty rutyn, skrzynka omp, wpisy z Telegrama, telefon-zadania.json), przyrost i koniec
wpisów, brak źródeł, kolejność dnia, trasy GET /flota/os, `jarvo flota os` i blok „Teraz we flocie” haka."""
from __future__ import annotations

import json
import os
import sqlite3
import subprocess
import sys
import time
import types
from pathlib import Path

import pytest
from conftest import REPO, load_script

OS = load_script("hq/plugin/os_floty.py", "jarvo_test_os_floty")
ROZ = load_script("hq/plugin/rozmowy.py", "jarvo_test_os_floty_rozmowy")
RAP = load_script("hq/plugin/raporty.py", "jarvo_test_os_floty_raporty")
OMP = load_script("hq/plugin/omp_sesje.py", "jarvo_test_os_floty_omp")
PRZ = load_script("hq/plugin/przenosne.py", "jarvo_test_os_floty_przenosne")
TERAZ = load_script("wiedza/plugin/flota_teraz.py", "jarvo_test_flota_teraz")

T0 = time.mktime((2026, 11, 28, 10, 0, 0, 0, 0, -1))        # 28.11 10:00 czasu lokalnego


def _godz(ts: float) -> str:
    return time.strftime("%H:%M", time.localtime(ts))


class Czytnik:
    """Atrapa czytnika panelu: odpowiedź tury."""

    def __init__(self):
        self.odpowiedzi = {("jarvo", "S1", 5): "Oferty w tabeli"}

    def odpowiedz_tury(self, agent, sesje, po_id):
        return self.odpowiedzi.get((agent, sesje[0], po_id), "")


def _zapisz_json(p: Path, d: dict) -> None:
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(json.dumps(d, ensure_ascii=False), encoding="utf-8")


def _przebieg(c, id_, *, agent="jarvo", stan="gotowe", t=T0, wpis=None, zaplecze="hermes", **inne):
    d = {"id": id_, "watek_id": "w1", "wpis_id": wpis, "agent": agent, "lancuch_id": id_, "stan": stan,
         "utworzony_at": t, "idem": f"i-{id_}", "zaplecze": zaplecze, **inne}
    c.execute(f"INSERT INTO przebiegi ({', '.join(d)}) VALUES ({', '.join('?' * len(d))})", list(d.values()))


@pytest.fixture
def swiat(tmp_path):
    dane = tmp_path / "dane"
    state = dane / "jarvo" / "state"
    r = ROZ.Rozmowy(state / "rozmowy.db")
    r.migruj()
    r.zamknij()
    c = sqlite3.connect(state / "rozmowy.db")
    c.execute("INSERT INTO watki (id, utworzony_at, aktywnosc_at) VALUES ('w1', ?, ?)", (T0, T0))
    c.execute("INSERT INTO watki (id, utworzony_at, aktywnosc_at) VALUES ('w2', ?, ?)", (T0, T0))
    c.execute("INSERT INTO czlonkowie (watek_id, agent, sesja_id, dodany_at) VALUES ('w1', 'jarvo', 'S1', ?)", (T0,))
    for i, (eid, tekst) in enumerate((("e1", "Znajdź 5 ofert OLX na telefonie\nszczegóły niżej"),
                                      ("e2", "Wyślij testowy SMS"))):
        c.execute("INSERT INTO wpisy (id, watek_id, seq, rodzaj, tekst, utworzony_at) VALUES (?, 'w1', ?, 'wlasciciel', ?, ?)",
                  (eid, i, tekst, T0))
    _przebieg(c, "p1", stan="pracuje", t=T0 + 60, wpis="e1", sesja_id="S1", user_msg_id=5,
              kroki=json.dumps([{"narzedzie": "terminal"}, {"komentarz": "patrzę"}, {"narzedzie": "mcp__phone__tap"}]))
    _przebieg(c, "p2", agent="s:op", zaplecze="omp", t=T0, wpis="e2", zakonczony_at=T0 + 30)
    _przebieg(c, "p3", stan="wlaczony", t=T0 + 90, dopisany_do="p1", payload=json.dumps({"prosba": "i jeszcze ceny"}))
    _przebieg(c, "p4", agent="jarvo-web", stan="blad", t=T0 + 10, zakonczony_at=T0 + 20,
              payload=json.dumps({"prosba": "Postaw stronę"}),
              blad=json.dumps({"kod": "model", "komunikat": "Praca się nie udała", "szczegoly": "max_iterations"}))
    # druga sesja tego samego profilu (28.11: SMS Jarva obok testu OLX na telefonie first)
    _przebieg(c, "p6", stan="pracuje", t=T0 + 300, sesja_id="S2", watek_id="w2",
              payload=json.dumps({"prosba": "Wyślij SMS do Michała"}))
    c.execute("INSERT INTO karty (task_id, watek_id, agent_zrodlo, utworzona_at) VALUES ('t1', 'w1', 'jarvo', ?)", (T0,))
    c.commit()
    c.close()

    k = sqlite3.connect(dane / "kanban.db")
    k.executescript("""
        CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT NOT NULL, body TEXT, assignee TEXT, status TEXT NOT NULL,
          created_by TEXT, created_at INTEGER NOT NULL, started_at INTEGER, completed_at INTEGER, result TEXT,
          last_failure_error TEXT, session_id TEXT, block_kind TEXT);
        CREATE TABLE task_links (parent_id TEXT NOT NULL, child_id TEXT NOT NULL, PRIMARY KEY (parent_id, child_id));
        CREATE TABLE task_runs (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT NOT NULL, status TEXT NOT NULL,
          started_at INTEGER NOT NULL, ended_at INTEGER, outcome TEXT, summary TEXT, error TEXT);
        CREATE TABLE task_events (id INTEGER PRIMARY KEY AUTOINCREMENT, task_id TEXT NOT NULL, run_id INTEGER,
          kind TEXT NOT NULL, payload TEXT, created_at INTEGER NOT NULL);""")
    karty = [("t1", "Strona OLX", "Zrób stronę", "jarvo-web", "running", "jarvo", T0 + 100, None, "S1", None),
             ("t2", "Plan strony", "", "jarvo", "done", "operator", T0 + 50, T0 + 80, None, None),
             ("t3", "Hasło do panelu", "", "jarvo-ads", "blocked", None, T0 + 120, None, None, "needs_input"),
             ("t4", "Render filmu", "", "jarvo-wideo", "archived", "jarvo", T0 + 130, None, None, None)]
    for t in karty:
        k.execute("INSERT INTO tasks (id, title, body, assignee, status, created_by, created_at, completed_at, session_id, "
                  "block_kind) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)", t)
        k.execute("INSERT INTO task_events (task_id, kind, created_at) VALUES (?, 'created', ?)", (t[0], t[6]))
    k.execute("INSERT INTO task_links VALUES ('t2', 't1')")
    k.execute("INSERT INTO task_runs (task_id, status, started_at, ended_at, outcome, summary) "
              "VALUES ('t2', 'done', ?, ?, 'completed', 'Plan gotowy')", (T0 + 51, T0 + 80))
    k.execute("INSERT INTO task_runs (task_id, status, started_at, ended_at, outcome, error) "
              "VALUES ('t4', 'crashed', ?, ?, 'crashed', 'ffmpeg padł')", (T0 + 131, T0 + 140))
    k.commit()
    k.close()

    rp = sqlite3.connect(state / "raporty.db")
    rp.executescript(RAP.SCHEMAT)
    rp.execute("INSERT INTO raporty VALUES ('jarvo/jarvo-daily-brief/a', 'jarvo', 'jarvo-daily-brief', 'Poranny brief', ?, "
               "'Brief dnia', 0)", (T0 - 7200,))
    rp.execute("INSERT INTO raporty VALUES ('jarvo-web/patrol/b', 'jarvo-web', 'patrol', 'Patrol', ?, 'padł', 1)", (T0 - 3600,))
    rp.commit()
    rp.close()

    sk = tmp_path / "op" / "skrzynka"
    (tmp_path / "op" / "sesje").mkdir(parents=True)
    _zapisz_json(dane / "jarvo" / "konfig" / "sesje.json", {"op": {
        "nazwa": "Operator", "skrzynka": str(sk), "panel": {"zaplecze": "omp", "sesje": str(tmp_path / "op" / "sesje"),
                                                             "sesja": "abcdef123456"}}})
    _zapisz_json(sk / "zrobione" / "panel-p2.json", {"zrodlo": "panel", "klucz": "p2", "odpowiedz": "SMS wysłany"})
    _zapisz_json(sk / "zrobione" / "20261128-093000-482.json", {
        "nazwa": "Operator", "tekst": "Sprawdź telefon first", "czas": "2026-11-28 09:30:00", "message_id": "482",
        "sekundy": 120, "tura": "20261128-093005-aaaaaa", "odpowiedz": "Telefon działa"})
    _zapisz_json(sk / "zrobione" / "20261128-080000-czuwanie.json", {
        "nazwa": "czuwanie", "tekst": "Czuwanie (skrypt): serwer wstał", "czas": "2026-11-28T08:00:00", "sekundy": 7,
        "tura": "20261128-080001-bbbbbb", "odpowiedz": "Przyjąłem"})
    _zapisz_json(sk / "bledy" / "20261128-070000-operator.json", {
        "nazwa": "Kernel", "tekst": "[Operator] zbadaj kartę", "czas": "2026-11-28 07:00:00", "zrodlo": "operator",
        "blad": "kod 1"})
    _zapisz_json(sk / "nowe" / "20261128-110000-500.json", {
        "nazwa": "Operator", "tekst": "Zrób zrzut ekranu", "czas": "2026-11-28 11:00:00", "message_id": "500"})
    _zapisz_json(sk / "nowe" / "20261128-110500-501.json", {
        "nazwa": "Operator", "tekst": "A potem następne", "czas": "2026-11-28 11:05:00", "message_id": "501"})
    _zapisz_json(sk / "stan.json", {"tura": {"id": "20261128-110005-cccccc", "pid": os.getpid(), "start": T0 + 3605,
                                             "klucze": []}})

    telefony = tmp_path / "stan" / "telefon-zadania.json"
    _zapisz_json(telefony, {"first": {"klucz": "sesja:S1", "t": T0 + 3650},
                            "pulpit": {"klucz": "karta:t1", "t": T0 + 3600},
                            "second": {"klucz": "sesja:TG1", "t": T0 + 3690},
                            "third": {"klucz": "sesja:STARA", "t": T0 - 5000}})
    zegar = [T0 + 3700]
    cz = Czytnik()
    z = OS.Zbieracz(state / "os-floty.db", dane=dane, rozmowy_db=state / "rozmowy.db", kanban_db=dane / "kanban.db",
                    raporty_db=state / "raporty.db", telefony=telefony, omp=OMP, czytnik=cz,
                    dom=tmp_path,
                    utajnij=lambda t: str(t).replace("sk-tajny", "[ukryte]"), zegar=lambda: zegar[0])
    yield types.SimpleNamespace(z=z, dane=dane, state=state, sk=sk, telefony=telefony, zegar=zegar,
                                plik=state / "os-floty.db")
    z.zamknij()


def _w(s, id_):
    return OS.wpis(s.plik, id_)


def test_zbieracz_wszystkie_zrodla(swiat):
    s = swiat
    zmiany = s.z.zbierz()
    assert len(zmiany) == len({z["id"] for z in zmiany}) >= 15
    assert all("prompt" not in z and "wynik_pelny" not in z for z in zmiany)
    p1 = _w(s, "p:p1")
    assert (p1["rodzaj"], p1["agent"], p1["zlecil"], p1["kanal"], p1["stan"]) == ("panel", "jarvo", "JARO", "panel", "w_toku")
    assert p1["tytul"] == "Znajdź 5 ofert OLX na telefonie" and p1["prompt"].endswith("szczegóły niżej")
    assert p1["wywolania"] == 2 and p1["zasoby"] == ["telefon:first"] and p1["watek_id"] == "w1" and p1["koniec_at"] is None
    assert p1["klucz"] == "sesja:S1" and _w(s, "p:p6")["klucz"] == "sesja:S2" and _w(s, "p:p6")["zasoby"] == []
    assert _w(s, "p:p2")["klucz"] is None                                # sesja omp: bez klucza strażnika
    p3 = _w(s, "p:p3")                                  # dopisek do trwającej tury: w toku razem z nią
    assert p3["stan"] == "w_toku" and p3["rodzic"] == "p:p1" and p3["tytul"] == "i jeszcze ceny"
    p2 = _w(s, "p:p2")
    assert (p2["agent"], p2["stan"], p2["wynik"], p2["koniec_at"]) == ("op", "gotowe", "SMS wysłany", T0 + 30)
    p4 = _w(s, "p:p4")
    assert p4["stan"] == "blad" and p4["wynik"] == "Praca się nie udała max_iterations" and p4["agent"] == "jarvo-web"
    k1 = _w(s, "k:t1")
    assert (k1["rodzaj"], k1["agent"], k1["zlecil"], k1["kanal"], k1["stan"]) == ("karta", "jarvo-web", "jarvo", "lista", "w_toku")
    assert k1["rodzic"] == "k:t2" and k1["watek_id"] == "w1" and k1["zasoby"] == ["pulpit"] and k1["start_at"] == T0 + 100
    assert k1["klucz"] == "karta:t1"
    assert (_w(s, "k:t2")["stan"], _w(s, "k:t2")["wynik"], _w(s, "k:t2")["zlecil"]) == ("gotowe", "Plan gotowy", "Operator")
    assert (_w(s, "k:t3")["stan"], _w(s, "k:t3")["zlecil"]) == ("pytanie", "JARO")
    assert (_w(s, "k:t4")["stan"], _w(s, "k:t4")["wynik"], _w(s, "k:t4")["koniec_at"]) == ("blad", "ffmpeg padł", T0 + 140)
    assert _w(s, "r:jarvo-web/patrol/b")["klucz"] is None
    r = _w(s, "r:jarvo-web/patrol/b")
    assert (r["rodzaj"], r["zlecil"], r["kanal"], r["stan"], r["start_at"], r["koniec_at"]) == \
        ("rutyna", "rutyna", "cron", "blad", T0 - 3600, T0 - 3600)
    assert _w(s, "r:jarvo/jarvo-daily-brief/a")["tytul"] == "Poranny brief"
    o = _w(s, "o:op:20261128-093000-482")
    assert (o["rodzaj"], o["agent"], o["zlecil"], o["kanal"], o["stan"], o["wynik"]) == \
        ("omp", "op", "JARO", "telegram", "gotowe", "Telefon działa")
    assert _godz(o["start_at"]) == "09:30" and o["koniec_at"] == time.mktime((2026, 11, 28, 9, 30, 5, 0, 0, -1)) + 120
    assert o["klucz"] is None
    cz = _w(s, "o:op:20261128-080000-czuwanie")
    assert (cz["zlecil"], cz["kanal"]) == ("rutyna", "cron")
    bl = _w(s, "o:op:20261128-070000-operator")
    assert (bl["stan"], bl["zlecil"], bl["kanal"], bl["wynik"]) == ("blad", "Operator", "terminal", "kod 1")
    assert _w(s, "o:op:20261128-110000-500")["stan"] == "w_toku"          # w trwającej turze
    assert _w(s, "o:op:20261128-110500-501")["stan"] == "czeka"          # czeka na następną turę
    assert OS.wpis(s.plik, "o:op:panel-p2") is None                      # panel to już przebieg p2
    assert _w(s, "p:p3")["klucz"] == "sesja:S1"                          # dopisek bez sesji: sesja członka wątku
    assert not [z for z in zmiany if z["id"].startswith("t:jarvo-lowca:")]
    assert s.z.zbierz() == []                                            # nic nowego: brak zdarzenia


@pytest.mark.parametrize("koniec, wynik", [("blad", "blad"), ("zatrzymane", "przerwane"), ("gotowe", "gotowe")])
def test_dopisek_rozpoznaje_koniec_tury_po_wpisie_a_nie_po_samym_odbiorze(swiat, koniec, wynik):
    s = swiat
    with sqlite3.connect(s.state / "rozmowy.db") as c:
        _przebieg(c, "cel", agent="s:op", zaplecze="omp", stan="pracuje", t=T0 + 500, wpis="e2")
        c.execute("INSERT INTO wpisy (id, watek_id, seq, rodzaj, tekst, dane, utworzony_at) "
                  "VALUES ('dop', 'w1', 17, 'wlasciciel', 'Sprawdź też jutro', ?, ?)",
                  (json.dumps({"dopisane_do": "cel"}), T0 + 510))
        _przebieg(c, "plus", agent="s:op", zaplecze="omp", stan="wlaczony", t=T0 + 510,
                  wpis="dop", zakonczony_at=T0 + 511)
    s.z.zbierz()
    assert _w(s, "p:plus")["stan"] == "w_toku"
    c.execute("UPDATE przebiegi SET stan=?, zakonczony_at=? WHERE id='cel'", (koniec, T0 + 560))
    c.commit()
    c.close()
    s.z.zbierz()
    wpis = _w(s, "p:plus")
    assert (wpis["stan"], wpis["rodzic"], wpis["koniec_at"]) == (wynik, "p:cel", T0 + 560)


def test_dopisek_nie_uznaje_obcej_tury_za_wlasna(swiat):
    s = swiat
    c = sqlite3.connect(s.state / "rozmowy.db")
    c.execute("INSERT INTO wpisy (id, watek_id, seq, rodzaj, tekst, dane, utworzony_at) "
              "VALUES ('dop', 'w2', 17, 'wlasciciel', 'Kiedy?', ?, ?)", (json.dumps({"dopisane_do": "p2"}), T0 + 510))
    _przebieg(c, "plus", agent="s:op", watek_id="w2", zaplecze="omp", stan="wlaczony", t=T0 + 510, wpis="dop")
    c.commit()
    c.close()
    s.z.zbierz()
    wpis = _w(s, "p:plus")
    assert (wpis["stan"], wpis["rodzic"]) == ("nieznany", None)


def test_tura_zwyklej_rozmowy_poza_osia(swiat):
    """Tura zwykłej rozmowy panelu (`czat` w payloadzie albo we wpisie właściciela) nie jest zadaniem floty: nie trafia
    do osi ani do haka „Teraz we flocie” (z niej nic nie wraca); tura po wzmiance agenta w tym wątku trafia."""
    s = swiat
    c = sqlite3.connect(s.state / "rozmowy.db")
    c.execute("INSERT INTO wpisy (id, watek_id, seq, rodzaj, tekst, dane, utworzony_at) "
              "VALUES ('e9', 'w2', 9, 'wlasciciel', 'znajdź waciki', '{\"czat\": true}', ?)", (T0,))
    _przebieg(c, "pc1", t=T0 + 400, wpis="e9", watek_id="w2", sesja_id="S2")
    _przebieg(c, "pc2", t=T0 + 410, watek_id="w2", sesja_id="S2", payload=json.dumps({"prosba": "a bambusowe?", "czat": True}))
    _przebieg(c, "pc3", agent="jarvo-web", t=T0 + 420, watek_id="w2", payload=json.dumps({"prosba": "@web zrób stronę"}))
    c.commit()
    c.close()
    s.z.zbierz()
    assert _w(s, "p:pc1") is None and _w(s, "p:pc2") is None and _w(s, "p:pc3")["agent"] == "jarvo-web"


@pytest.mark.parametrize("zmiana", ["dopisek", "ponowne_rowid", "inna_baza"])
def test_wczorajsze_zadanie_trafia_do_kalendarza_niezaleznie_od_kolejnosci_zapisu(swiat, zmiana):
    s = swiat
    s.z.zbierz()
    plik = s.state / "rozmowy.db"
    if zmiana == "inna_baza":
        s.z.zamknij()
        kopia = s.state / "przywrocone.db"
        src, dst = sqlite3.connect(plik), sqlite3.connect(kopia)
        try:
            src.backup(dst)
        finally:
            dst.close()
            src.close()
        kopia.replace(plik)
    c = sqlite3.connect(plik)
    try:
        if zmiana == "inna_baza":
            # Ten sam ostatni wpis w obu kopiach, różnią się starszym zleceniem.
            c.execute("UPDATE przebiegi SET id = 'dawny', utworzony_at = ? WHERE id = 'p4'", (T0 - 86400,))
        else:
            if zmiana == "ponowne_rowid":
                c.execute("DELETE FROM przebiegi WHERE id = 'p6'")
            _przebieg(c, "dawny", t=T0 - 86400, payload=json.dumps({"prosba": "Yesterday's delivery"}))
        c.commit()
    finally:
        c.close()
    s.z.zbierz()
    wczoraj = OS.lista(s.plik, "2026-11-27", teraz=s.zegar[0])
    assert "2026-11-27" in wczoraj["dni"]
    assert [w["id"] for w in wczoraj["zadania"]] == ["p:dawny"]
    assert _w(s, "p:p4")["tytul"] == "Postaw stronę"
    assert not any(w["id"] == "p:dawny" for w in s.z.zbierz())


def test_przyrost_koniec_i_historia(swiat):
    s = swiat
    s.z.zbierz()
    c = sqlite3.connect(s.state / "rozmowy.db")
    c.execute("UPDATE przebiegi SET stan = 'gotowe', zakonczony_at = ? WHERE id = 'p1'", (T0 + 3690,))
    c.execute("DELETE FROM przebiegi WHERE id = 'p2'")                  # rozmowa usunięta: wpis osi zostaje
    _przebieg(c, "p5", agent="jarvo-lowca", stan="kolejka", t=T0 + 3695, payload=json.dumps({"prosba": "Nowe"}))
    c.commit()
    c.close()
    k = sqlite3.connect(s.dane / "kanban.db")
    k.execute("UPDATE tasks SET status = 'done', completed_at = ?, result = 'Strona stoi' WHERE id = 't1'", (T0 + 3698,))
    k.execute("INSERT INTO task_events (task_id, kind, created_at) VALUES ('t1', 'completed', ?)", (T0 + 3698,))
    k.commit()
    k.close()
    rp = sqlite3.connect(s.state / "raporty.db")
    rp.execute("INSERT INTO raporty VALUES ('jarvo/x/c', 'jarvo', 'x', 'Wieczorny', ?, 'ok', 0)", (T0 + 3000,))
    rp.commit()
    rp.close()
    nowa = s.sk / "nowe" / "20261128-110000-500.json"
    _zapisz_json(s.sk / "zrobione" / nowa.name, {**json.loads(nowa.read_text(encoding="utf-8")), "odpowiedz": "Zrzut zrobiony",
                                                  "sekundy": 30, "tura": "20261128-110005-cccccc"})
    nowa.unlink()
    _zapisz_json(s.sk / "stan.json", {"tura": None})
    s.zegar[0] = T0 + 3720
    zmiany = {z["id"]: z for z in s.z.zbierz()}
    assert set(zmiany) == {"p:p1", "p:p3", "p:p5", "k:t1", "r:jarvo/x/c", "o:op:20261128-110000-500"}
    p1 = _w(s, "p:p1")
    assert (p1["stan"], p1["koniec_at"], p1["wynik"], p1["zasoby"]) == ("gotowe", T0 + 3690, "Oferty w tabeli", ["telefon:first"])
    assert _w(s, "p:p3")["stan"] == "gotowe"
    assert _w(s, "p:p2")["wynik"] == "SMS wysłany"
    assert (_w(s, "k:t1")["stan"], _w(s, "k:t1")["wynik"], _w(s, "k:t1")["zasoby"]) == ("gotowe", "Strona stoi", ["pulpit"])
    assert _w(s, "o:op:20261128-110000-500")["wynik"] == "Zrzut zrobiony"
    assert zmiany["p:p5"]["stan"] == "czeka" and zmiany["p:p5"]["zmieniono_at"] == T0 + 3720


def test_zamyka_otwarty_wpis_telegrama(swiat):
    s = swiat
    id_ = f"t:jarvo-lowca:TG1:{int(T0)}"
    s.z._zapisz(s.z._wpis(id_=id_, rodzaj="telegram", agent="jarvo-lowca", zlecil="JARO", kanal="telegram",
                          stan="w_toku", start_at=T0, prompt="Sprawdź pocztę", zasoby=["telefon:second"]))
    s.z._ustaw_znak(f"tg:{id_}", 10)
    s.z._baza().commit()
    s.zegar[0] += 86400
    assert [w["id"] for w in s.z.zbierz() if w["id"].startswith("t:")] == [id_]
    w = _w(s, id_)
    assert (w["stan"], w["koniec_at"], w["prompt"], w["zasoby"]) == (
        "przerwane", s.zegar[0], "Sprawdź pocztę", ["telefon:second"])
    assert not s.z._znak(f"tg:{id_}")
    s.zegar[0] += 60
    assert not any(w["id"].startswith("t:") for w in s.z.zbierz())


def test_omp_tura_zgubiona_konczy_wpis(swiat):
    s = swiat
    s.z.zbierz()
    (s.sk / "nowe" / "20261128-110000-500.json").unlink()                 # ani w zrobione, ani w bledy
    _zapisz_json(s.sk / "stan.json", {"tura": None})
    s.z.zbierz()
    w = _w(s, "o:op:20261128-110000-500")
    assert (w["stan"], w["koniec_at"]) == ("przerwane", T0 + 3700)


def test_brak_zrodel_nie_przeszkadza(tmp_path):
    z = OS.Zbieracz(tmp_path / "os.db", dane=tmp_path / "brak", rozmowy_db=tmp_path / "brak.db",
                    kanban_db=tmp_path / "brak2.db", raporty_db=tmp_path / "brak3.db", telefony=tmp_path / "t.json",
                    omp=OMP, czytnik=None, dom=tmp_path)
    assert z.zbierz() == []
    assert OS.lista(tmp_path / "os.db", "2026-11-28")["zadania"] == []
    assert OS.lista(tmp_path / "nie-ma.db", "2026-11-28") == {"dzien": "2026-11-28", "dni": [], "zadania": []}
    assert OS.wpis(tmp_path / "nie-ma.db", "p:x") is None
    z.zamknij()
    # prompty i wyniki tylko dla właściciela: POSIX tryb 0600, Windows lista dostępu (os.chmod niczego tam nie chroni)
    if os.name == "nt":
        assert PRZ.tylko_dla_wlasciciela(tmp_path / "os.db")
    else:
        assert oct((tmp_path / "os.db").stat().st_mode & 0o777) == "0o600"


def test_kolejnosc_dnia_filtr_i_dni(swiat):
    s = swiat
    s.z.zbierz()
    d = OS.lista(s.plik, "2026-11-28", teraz=T0 + 3700)
    stany = [z["stan"] for z in d["zadania"]]
    otwarte = [z for z in d["zadania"] if z["stan"] in ("w_toku", "pytanie")]
    assert stany[:len(otwarte)] == [z["stan"] for z in otwarte]           # w toku i pytania na górze
    assert [z["start_at"] for z in otwarte] == sorted(z["start_at"] for z in otwarte)
    reszta = [z["start_at"] for z in d["zadania"][len(otwarte):]]
    assert reszta == sorted(reszta, reverse=True)
    assert d["dni"] == ["2026-11-28"] and d["dzien"] == "2026-11-28"
    assert {z["agent"] for z in OS.lista(s.plik, "2026-11-28", "op", teraz=T0)["zadania"]} == {"op"}
    assert OS.lista(s.plik, "2026-11-27", teraz=T0)["zadania"] == []
    with pytest.raises(ValueError):
        OS.lista(s.plik, "28.11.2026")


def test_runda_co_5_s(swiat):
    s = swiat
    assert s.z.runda()                                                    # pierwszy obieg: zmiany
    s.zegar[0] += 2
    assert s.z.runda() is None                                            # przed upływem 5 s nic nie czyta
    s.zegar[0] += 4
    assert s.z.runda() is None                                            # nic nowego


def test_trasy(swiat, monkeypatch):
    fastapi = pytest.importorskip("fastapi")
    from fastapi.testclient import TestClient
    s = swiat
    s.z.zbierz()
    router = fastapi.APIRouter()
    OS.dolacz(router, plik=s.plik)
    app = fastapi.FastAPI()
    app.include_router(router)
    c = TestClient(app)
    d = c.get("/flota/os", params={"dzien": "2026-11-28"}).json()
    assert d["dzien"] == "2026-11-28" and "p:p1" in [z["id"] for z in d["zadania"]]
    assert all("prompt" not in z for z in d["zadania"]) and isinstance(d["zadania"][0]["zasoby"], list)
    assert {z["agent"] for z in c.get("/flota/os", params={"dzien": "2026-11-28", "agent": "jarvo-web"}).json()["zadania"]} \
        == {"jarvo-web"}
    w = c.get("/flota/os/p:p1").json()["zadanie"]
    assert w["prompt"].startswith("Znajdź") and w["zasoby"] == ["telefon:first"]
    assert c.get("/flota/os/o:op:20261128-093000-482").status_code == 200
    assert c.get("/flota/os/p:nie-ma").status_code == 404
    assert c.get("/flota/os/..%2F..").status_code == 404
    assert c.get("/flota/os", params={"dzien": "jutro"}).json()["blad"]["kod"] == "zle_dane"
    assert c.get("/flota/os", headers={"Sec-Fetch-Site": "cross-site"}).status_code == 403
    d = c.get("/flota/os", params={"q": "wyslij SMS", "agent": "jarvo,op"}).json()
    assert {"p:p2", "p:p6"} <= {z["id"] for z in d["zadania"]} and d["trafien"] == len(d["zadania"])
    assert "prompt" not in d["zadania"][0] and "dzien" not in d
    assert c.get("/flota/os", params={"q": "x" * 201}).json()["blad"]["kod"] == "zle_dane"
    assert c.get("/flota/os", params={"q": "sms", "agent": "jarvo,../x"}).status_code == 422
    assert c.get("/flota/os", params={"q": "  ", "dzien": "2026-11-28"}).json()["dzien"] == "2026-11-28"

    def poza_zakresem(_data):
        raise OverflowError

    monkeypatch.setattr(OS.time, "mktime", poza_zakresem)
    odp = c.get("/flota/os", params={"dzien": "1900-01-01"})
    assert odp.status_code == 422 and odp.json()["blad"]["kod"] == "zle_dane"


@pytest.mark.parametrize("en,powod", [(False, "odwołane przyciskiem w panelu"), (True, "cancelled from the dashboard")])
def test_przycisk_odwolania_przekazuje_powod_i_nie_obiecuje_zatrzymania(swiat, monkeypatch, en, powod):
    fastapi = pytest.importorskip("fastapi")
    from fastapi.testclient import TestClient

    s = swiat
    user = s.dane / "jarvo" / "knowledge" / "user"
    user.mkdir(parents=True)
    (user / "USER.md").write_text("Imię: Ania\n" + ("- Język: angielski: pisz po angielsku\n" if en else "- Język: polski\n"),
                                  encoding="utf-8")
    with sqlite3.connect(s.dane / "kanban.db") as db:
        db.execute("UPDATE tasks SET id = 't_aa' WHERE id = 't1'")
    db.close()
    s.z.zbierz()
    # Granica testu: zamiast zatrzymywania procesów dziecko zapisuje otrzymane argumenty.
    start = s.dane / "start.py"
    start.write_text("import json, sys, pathlib\n"
                     "pathlib.Path('args.json').write_text(json.dumps(sys.argv[1:]))\n"
                     "print(json.dumps({'kod': 1, 'nieznane': True, 'zywe': []}))\n"
                     "sys.exit(1)\n", encoding="utf-8")
    monkeypatch.setattr(OS, "START", start)
    router = fastapi.APIRouter()
    OS.dolacz(router, plik=s.plik)
    app = fastapi.FastAPI()
    app.include_router(router)
    with TestClient(app) as c:
        wynik = c.post("/flota/os/k:t_aa/odwolaj").json()["odwolanie"]
    assert wynik["nieznane"] is True and wynik["ok"] is False
    assert json.loads((s.dane / "args.json").read_text()) == ["flota", "stop", "--json", "t_aa", powod]


def test_trasa_wpis_rutyny_ze_slashem(swiat):
    """Wpis rutyny ma id `r:<profil>/<rodzaj>/<plik>` (z ukośnikami): kliknięcie na osi woła
    GET /flota/os/r%3Ajarvo%2Fjarvo-daily-brief%2Fa i ma zwrócić 200 z pełnym wpisem."""
    fastapi = pytest.importorskip("fastapi")
    from fastapi.testclient import TestClient

    s = swiat
    s.z.zbierz()
    router = fastapi.APIRouter()
    OS.dolacz(router, plik=s.plik)
    app = fastapi.FastAPI()
    app.include_router(router)
    c = TestClient(app)
    r = c.get("/flota/os/r%3Ajarvo%2Fjarvo-daily-brief%2Fa")
    assert r.status_code == 200, r.text
    w = r.json()["zadanie"]
    assert w["id"] == "r:jarvo/jarvo-daily-brief/a" and w["tytul"] == "Poranny brief"


def test_cli_flota_os(swiat, capsys):
    from jarvo import cli, os_floty_cli
    s = swiat
    s.z.zbierz()
    u = types.SimpleNamespace(jarvo_dane=s.dane / "jarvo")
    a = cli._parser().parse_args(["flota", "os", "--dzien", "2026-11-28"])
    assert a.funkcja is os_floty_cli.polecenie_flota
    assert a.funkcja(u, a, [], None) == 0
    out = capsys.readouterr().out
    assert "Oś floty 2026-11-28" in out and "Teraz (w toku i pytania):" in out
    assert "jarvo-web ← jarvo (lista)  Strona OLX [pulpit]  #k:t1" in out and "Wyślij testowy SMS" in out
    a = cli._parser().parse_args(["flota", "os", "--pelne", "p:p1"])
    assert a.funkcja(u, a, [], None) == 0
    out = capsys.readouterr().out
    assert "Prompt:\nZnajdź 5 ofert OLX na telefonie\nszczegóły niżej" in out and "zasoby: telefon:first" in out
    a = cli._parser().parse_args(["flota", "os", "--dzien", "2026-11-28", "--agent", "op", "--json"])
    assert a.funkcja(u, a, [], None) == 0
    assert {z["agent"] for z in json.loads(capsys.readouterr().out)["zadania"]} == {"op"}
    a = cli._parser().parse_args(["flota", "os", "--pelne", "p:nie-ma"])
    assert a.funkcja(u, a, [], None) == 1
    _historia(s)
    a = cli._parser().parse_args(["flota", "os", "--szukaj", "ZOLW"])
    assert a.funkcja(u, a, [], None) == 0
    out = capsys.readouterr().out
    assert out.startswith("Oś floty, szukanie „ZOLW”: 3 trafienia") and "Pełny wpis: jarvo flota os --pelne <id>" in out
    assert [os_floty_cli._trafien(n) for n in (0, 1, 2, 5, 12, 22, 28)] == [
        "0 trafień", "1 trafienie", "2 trafienia", "5 trafień", "12 trafień", "22 trafienia", "28 trafień"]
    linie = out.splitlines()
    assert linie[1].startswith("2026-11-26 ") and linie[1].endswith("#t:z1")
    assert linie[2].lstrip().startswith("prompt: …") and "żółwia" in linie[2]
    a = cli._parser().parse_args(["flota", "os", "--szukaj", "zolw", "--agent", "op", "--json"])
    assert a.funkcja(u, a, [], None) == 0
    assert [z["id"] for z in json.loads(capsys.readouterr().out)["zadania"]] == ["t:z2"]
    a = cli._parser().parse_args(["flota", "os", "--szukaj", "  "])
    assert a.funkcja(u, a, [], None) == 2


def test_cli_flota_os_po_angielsku(swiat, capsys):
    from jarvo import cli
    s = swiat
    s.z.zbierz()
    _historia(s)
    s.z._zapisz(s.z._wpis(id_="t:c", rodzaj="panel", agent="jarvo", zlecil="JARO", kanal="lista", stan="nieznany",
                          prompt="Oferta 7\nprzetłumacz", wlasne="przetłumacz", start_at=T0, koniec_at=T0 + 5))
    s.z._baza().commit()
    u = types.SimpleNamespace(jarvo_dane=s.dane / "jarvo")
    user = u.jarvo_dane / "knowledge" / "user"

    def flota(*argi):
        a = cli._parser().parse_args(["flota", *argi])
        return a.funkcja(u, a, [], None), capsys.readouterr()
    assert "Zlecenie:\nprzetłumacz\n\nCała wiadomość z wklejonym cytatem:\nOferta 7\nprzetłumacz" in flota("os", "--pelne", "t:c")[1].out
    user.mkdir(parents=True)
    (user / "USER.md").write_text("- Język: angielski: pisz po angielsku\n", encoding="utf-8")
    out = flota("os", "--dzien", "2026-11-28")[1].out
    assert out.startswith("Fleet timeline 2026-11-28:") and "Now (running and questions):" in out and "Queued:" in out
    assert "jarvo-web ← jarvo (task list)  Strona OLX" in out and "Full entry: jarvo flota os --pelne <id>" in out
    assert "unknown   jarvo ← owner (task list)  przetłumacz" in out
    out = flota("os", "--pelne", "t:c")[1].out
    assert "requested by owner" in out and "Request:\nprzetłumacz\n\nWhole message with the pasted quote:\nOferta 7" in out
    assert "Result:\n(none)" in out
    assert flota("os", "--szukaj", "zolw")[1].out.startswith("Fleet timeline, search “zolw”: 3 matches")
    assert flota("os", "--pelne", "p:nie-ma")[1].err == "There is no task p:nie-ma on the fleet timeline.\n"
    assert flota("os", "--szukaj", " ")[0] == 2 and flota("os", "--dzien", "x")[1].err == "Give the day as YYYY-MM-DD.\n"


def test_cli_flota_stop_odwoluje_zadanie_i_konczy_jego_procesy(tmp_path, capsys, monkeypatch):
    """`jarvo flota stop`: zapis odwołania, komentarz i archiwum na liście zadań, koniec wszystkich procesów zadania;
    kod 0 tylko, gdy żaden nie żyje (8.12 „zatrzymane” zadanie pracowało dalej)."""
    import subprocess
    from jarvo import cli, os_floty_cli, sprzatanie_kart
    u = types.SimpleNamespace(dane=tmp_path / "dane", program=tmp_path / "program", stan=tmp_path / "stan",
                              jarvo_dane=tmp_path / "dane" / "jarvo")
    u.program.mkdir()
    (u.program / "current.json").write_text(json.dumps({"hermes": str(tmp_path / "hermes")}), encoding="utf-8")
    monkeypatch.setattr(sprzatanie_kart, "_systemctl", lambda: "/usr/bin/systemctl")
    monkeypatch.setattr(os_floty_cli, "_srodowisko", lambda u, ot: {})
    zywe, wywolania = ["hermes-worker-kanban-t_5b554892-run-271.scope"], []

    def uruchom(argv, **kw):
        wywolania.append([str(x) for x in argv])
        if "list-units" in argv:
            return subprocess.CompletedProcess(argv, 0, "".join(f"{s} loaded active running x\n" for s in zywe), "")
        if "stop" in argv:
            zywe.clear()
        return subprocess.CompletedProcess(argv, 0, "", "")

    a = cli._parser().parse_args(["flota", "stop", "t_5b554892", "Nie", "ponawiaj", "zakupu"])
    assert os_floty_cli.polecenie_stop(u, a, None, uruchom=uruchom) == 0
    out = capsys.readouterr().out
    assert "odwołane przez właściciela" in out and "żywe procesy zadania: brak" in out
    assert sprzatanie_kart.odwolane(u.dane)["t_5b554892"]["powod"] == "Nie ponawiaj zakupu"
    hermes = [w for w in wywolania if "hermes_cli.main" in w]
    assert [w[w.index("kanban") + 1] for w in hermes] == ["comment", "archive"] and hermes[1][-1] == "t_5b554892"
    assert any("Nie ponawiaj zakupu" in x for x in hermes[0])
    a = cli._parser().parse_args(["flota", "stop", "nie-numer", "powód"])
    assert os_floty_cli.polecenie_stop(u, a, None, uruchom=uruchom) == 2


def test_blok_teraz_we_flocie(swiat):
    s = swiat
    s.z.zbierz()
    teraz = T0 + 3700
    blok = TERAZ.blok(s.plik, s.telefony, "jarvo", {"sesja:S1"}, teraz)
    linie = blok.splitlines()
    assert linie[0] == TERAZ.NAGLOWEK and len(linie) <= TERAZ.MAKS_LINII
    assert "jarvo-web · Strona OLX · od 10:01 · pulpit" in linie
    assert "jarvo-ads · Hasło do panelu (czeka na odpowiedź) · od 10:02" in linie
    assert "jarvo (twoja inna rozmowa) · Wyślij SMS do Michała · od 10:05" in linie
    assert not any("Znajdź 5 ofert" in x or "i jeszcze ceny" in x for x in linie)   # własna sesja S1 (i jej dopisek)
    assert not any("telefon:first" in x for x in linie)                  # telefon własnej sesji
    assert not any("third" in x for x in linie)                          # krok sprzed 10 min: wolny
    # cudza sesja na telefonie first (Jarvo z innego profilu): urządzenie zajęte
    blok = TERAZ.blok(s.plik, s.telefony, "jarvo-web", set(), teraz)
    assert "jarvo · Znajdź 5 ofert OLX na telefonie · od 10:01 · telefon:first" in blok.splitlines()
    # karta widzi wszystko poza sobą, z pulpitem karty też nie
    blok = TERAZ.blok(s.plik, s.telefony, "jarvo-web", {"karta:t1"}, teraz)
    assert "Strona OLX" not in blok and "pulpit" not in blok
    assert TERAZ.blok(s.plik.with_name("brak.db"), s.telefony.with_name("brak.json"), "jarvo", set(), teraz) == ""
    start = time.perf_counter()
    for _ in range(20):
        TERAZ.blok(s.plik, s.telefony, "jarvo", {"sesja:S1"}, teraz)
    assert (time.perf_counter() - start) / 20 < 0.05                    # rząd milisekund (zapas na wolny CI)


def test_dwie_sesje_jednego_profilu(swiat):
    """28.11: test OLX i SMS Jarva to dwie sesje profilu `jarvo`; druga sesja widzi pierwszą z zajętym telefonem
    (zasób dopasowany po kluczu `sesja:<id>` z telefon-zadania.json), a pierwsza drugą bez telefonu."""
    s = swiat
    s.z.zbierz()
    teraz = T0 + 3700
    linie = TERAZ.blok(s.plik, s.telefony, "jarvo", {"sesja:S2"}, teraz).splitlines()
    assert "jarvo (twoja inna rozmowa) · Znajdź 5 ofert OLX na telefonie · od 10:01 · telefon:first" in linie
    assert "jarvo (twoja inna rozmowa) · i jeszcze ceny · od 10:01 · telefon:first" in linie   # dopisek tej sesji
    assert not any("Wyślij SMS do Michała" in x for x in linie)
    assert not any(x.startswith("telefon:first ·") for x in linie)      # telefon przy zadaniu, nie osobno
    # strażnik przeniósł first na sesję S2: zasób dochodzi do jej wpisu, u S1 zostaje z historii
    _zapisz_json(s.telefony, {"first": {"klucz": "sesja:S2", "t": T0 + 3710}})
    s.zegar[0] = T0 + 3715
    assert [z["id"] for z in s.z.zbierz()] == ["p:p6"]
    assert _w(s, "p:p6")["zasoby"] == ["telefon:first"]
    linie = TERAZ.blok(s.plik, s.telefony, "jarvo", {"sesja:S1"}, T0 + 3715).splitlines()
    assert "jarvo (twoja inna rozmowa) · Wyślij SMS do Michała · od 10:05 · telefon:first" in linie


def test_migracja_starej_bazy_bez_klucza(swiat):
    """Baza osi sprzed kolumny `klucz` (pierwszy kształt kontraktu): kolumna dochodzi przy otwarciu, stare wpisy
    zostają, otwarte dostają klucz w następnym obiegu."""
    s = swiat
    stary = sqlite3.connect(s.plik)
    stary.executescript(OS.SCHEMAT.replace("  klucz TEXT,\n", ""))
    stary.execute("INSERT INTO zadania (id, rodzaj, agent, zlecil, kanal, tytul, stan, start_at, zmieniono_at) "
                  "VALUES ('p:historia', 'panel', 'jarvo', 'JARO', 'panel', 'Stare zadanie', 'gotowe', ?, ?)", (T0 - 9e4, T0))
    stary.execute("INSERT INTO zadania (id, rodzaj, agent, zlecil, kanal, tytul, stan, start_at, zmieniono_at) "
                  "VALUES ('p:p1', 'panel', 'jarvo', 'JARO', 'panel', 'Znajdź 5 ofert', 'w_toku', ?, ?)", (T0 + 60, T0))
    stary.commit()
    assert "klucz" not in {r[1] for r in stary.execute("PRAGMA table_info(zadania)")}
    stary.close()
    assert OS.wpis(s.plik, "p:historia")["tytul"] == "Stare zadanie"       # odczyt przed startem panelu z nową wersją
    s.z.zbierz()
    c = sqlite3.connect(s.plik)
    assert "wlasne" in {r[1] for r in c.execute("PRAGMA table_info(zadania)")}
    assert "klucz" in {r[1] for r in c.execute("PRAGMA table_info(zadania)")}
    assert "zadania_klucz" in {r[0] for r in c.execute("SELECT name FROM sqlite_master WHERE type = 'index'")}
    c.close()
    assert _w(s, "p:historia")["tytul"] == "Stare zadanie" and _w(s, "p:historia")["klucz"] is None
    assert (_w(s, "p:p1")["klucz"], _w(s, "p:p1")["zasoby"]) == ("sesja:S1", ["telefon:first"])


def _historia(s):
    """Trzy wpisy z „żółwiem” z trzech dni przed fixturą: w głębi promptu (tytuł bez słowa), w tytule, w wyniku."""
    dzien = lambda d, h: time.mktime((2026, 11, d, h, 0, 0, 0, 0, -1))                     # noqa: E731
    prompt = "Zadanie na rano\n" + "szczegóły " * 30 + "potem kup żółwia w sklepie zoologicznym i wyślij SMS"
    for w in (dict(id_="t:z1", agent="jarvo", prompt=prompt, start_at=dzien(26, 9), wynik="Kupione"),
              dict(id_="t:z2", agent="op", prompt="ŻÓŁW w ogrodzie", start_at=dzien(25, 9), wynik="ok"),
              dict(id_="t:z3", agent="jarvo-web", prompt="Narysuj logo", start_at=dzien(24, 9),
                   wynik="Gotowe: Żółw narysowany na zielono")):
        s.z._zapisz(s.z._wpis(rodzaj="telegram", zlecil="JARO", kanal="telegram", stan="gotowe",
                              koniec_at=w["start_at"] + 60, **w))
    s.z._baza().commit()


def test_szukanie_bez_znakow_wiele_dni_i_agent(swiat):
    """JARO 28.11 „szukać wiadomości wysłanych”: fraza bez wielkości liter i polskich znaków po treści zlecenia (całej,
    nie tylko tytule), tytule i wyniku, ze wszystkich dni od najnowszego, z filtrem agentów i liczbą trafień."""
    assert OS.normuj("Żółw ŁÓDŹ Część") == "zolw lodz czesc" and OS.normuj("e\u0301") == "e"   # jak osfNormuj
    assert OS.slowa_frazy("  Żółw  zolw SMS ") == ["zolw", "sms"] and OS.slowa_frazy("   ") == []
    s = swiat
    s.z.zbierz()
    _historia(s)
    d = OS.lista(s.plik, q="ZOLW", teraz=T0)
    assert "dzien" not in d and d["q"] == "ZOLW"
    assert [z["id"] for z in d["zadania"]] == ["t:z1", "t:z2", "t:z3"]            # trzy dni, od najnowszego
    assert d["trafien"] == 3 and d["agenci"] == {"jarvo": 1, "jarvo-web": 1, "op": 1}
    assert all("prompt" not in z and "wynik_pelny" not in z for z in d["zadania"])
    z1, z2, z3 = d["zadania"]
    assert z1["tytul"] == "Zadanie na rano" and z1["trafienie"]["pole"] == "prompt"
    assert z1["trafienie"]["tekst"].startswith("…") and "kup żółwia w sklepie" in z1["trafienie"]["tekst"]
    assert z2["trafienie"] is None                                                 # słowo w tytule: bez fragmentu
    assert z3["trafienie"] == {"pole": "wynik", "tekst": "Gotowe: Żółw narysowany na zielono"}
    assert [z["id"] for z in OS.lista(s.plik, q="żółw sklep")["zadania"]] == ["t:z1"]   # każde słowo musi być
    sms = OS.lista(s.plik, q="sms")
    assert {"t:z1", "p:p2", "p:p6"} <= {z["id"] for z in sms["zadania"]}           # z fixturą: inny dzień i dziś
    # filtr agenta (jeden albo kilku): trafienia liczone dla filtra, `agenci` zawsze wszyscy (chipy)
    d = OS.lista(s.plik, None, "op", q="zolw")
    assert [z["id"] for z in d["zadania"]] == ["t:z2"] and d["trafien"] == 1 and len(d["agenci"]) == 3
    assert [z["id"] for z in OS.szukaj(s.plik, "zolw", "op,jarvo-web")["zadania"]] == ["t:z2", "t:z3"]
    d = OS.szukaj(s.plik, "zolw", limit=1)
    assert len(d["zadania"]) == 1 and d["trafien"] == 3
    # pusta fraza: zwykły dzień w lista, pusty wynik w szukaj
    assert OS.lista(s.plik, "2026-11-28", q="   ", teraz=T0 + 3700)["dzien"] == "2026-11-28"
    assert OS.szukaj(s.plik, "  ") == {"q": "", "trafien": 0, "agenci": {}, "zadania": []}
    assert OS.szukaj(s.plik.with_name("brak.db"), "zolw")["zadania"] == []
    assert OS.lista(s.plik, q="hipopotam")["zadania"] == []
    start = time.perf_counter()
    for _ in range(20):
        OS.lista(s.plik, q="sms")
    assert (time.perf_counter() - start) / 20 < 0.05


def test_szukanie_baza_sprzed_kolumny(swiat):
    """Baza osi sprzed szukania: odczyt szuka wolniej bez kolumny, zbieracz dokłada `szukaj` w miejscu bez utraty
    wpisów, nowy wpis ma ją od razu."""
    s = swiat
    stary = sqlite3.connect(s.plik)
    stary.executescript(OS.SCHEMAT.replace(",\n  szukaj TEXT NOT NULL DEFAULT ''", ""))
    stary.execute("INSERT INTO zadania (id, rodzaj, agent, zlecil, kanal, tytul, prompt, stan, start_at, zmieniono_at) "
                  "VALUES ('p:historia', 'panel', 'jarvo', 'JARO', 'panel', 'Stare', 'Kup ŻÓŁWIA', 'gotowe', ?, ?)",
                  (T0 - 9e4, T0))
    stary.commit()
    assert "szukaj" not in {r[1] for r in stary.execute("PRAGMA table_info(zadania)")}
    stary.close()
    assert [z["id"] for z in OS.szukaj(s.plik, "zolwia")["zadania"]] == ["p:historia"]
    s.z.zbierz()
    c = sqlite3.connect(s.plik)
    assert c.execute("SELECT szukaj FROM zadania WHERE id = 'p:historia'").fetchone()[0] == "stare\nkup zolwia\n"
    assert c.execute("SELECT COUNT(*) FROM zadania WHERE szukaj = ''").fetchone()[0] == 0
    assert c.execute("SELECT szukaj FROM zadania WHERE id = 'p:p6'").fetchone()[0].startswith("wyslij sms do michala")
    c.close()
    assert _w(s, "p:historia")["prompt"] == "Kup ŻÓŁWIA" and "szukaj" not in _w(s, "p:historia")
    assert [z["id"] for z in OS.szukaj(s.plik, "zolwia")["zadania"]] == ["p:historia"]


def test_zyje_pyta_o_proces_bez_sygnalu():
    """Stan tury pyta `omp_sesje.zyje(pid)`. Na Windows `os.kill(pid, 0)` to CTRL_C_EVENT dla konsoli pytającego:
    zestaw testów kończył się KeyboardInterrupt chwilę po pierwszym takim pytaniu (CI 30.11, testy osi floty)."""
    zakonczony = subprocess.Popen([sys.executable, "-c", "pass"])
    zakonczony.wait()
    try:
        assert OMP.zyje(os.getpid()) is True and OMP.zyje(str(os.getpid())) is True
        assert OMP.zyje(zakonczony.pid) is False
        assert OMP.zyje(None) is False and OMP.zyje("x") is False
        time.sleep(0.5)                                  # Ctrl+C z konsoli dochodzi do głównego wątku z opóźnieniem
    except KeyboardInterrupt:
        pytest.fail("zyje() wysłało Ctrl+C do konsoli testów", pytrace=False)


def test_modul_bez_zaleznosci_hermesa():
    """CLI i hak ładują moduły po ścieżce (bez pakietu, bez FastAPI w chwili importu)."""
    src = (REPO / "hq" / "plugin" / "os_floty.py").read_text(encoding="utf-8")
    assert "from __future__ import annotations" not in src                # adnotacje tras = klasy FastAPI
    assert "import fastapi" not in src.split("def dolacz")[0]


def _zbieracz_z_czytnikiem(swiat, tmp_path):
    """Zbieracz na pełnym świecie testu z prawdziwym Czytnikiem na atrapie state.db (dzierżawa Telegrama)."""
    import stan_hermesa

    cz_mod = load_script("hq/plugin/czytnik.py", "jarvo_test_os_floty_czytnik")
    profile_root = tmp_path / "profiles"
    (profile_root / "jarvo-lowca").mkdir(parents=True, exist_ok=True)
    sdb = stan_hermesa.zbuduj(profile_root / "jarvo-lowca" / "state.db")
    conn = sqlite3.connect(sdb)
    conn.execute("INSERT INTO sessions (id, source, started_at) VALUES ('TG1', 'telegram', ?)", (T0 + 190,))
    conn.execute("INSERT INTO messages (session_id, role, content, timestamp) VALUES ('TG1', 'user', 'Sprawdź pocztę', ?)",
                 (T0 + 200,))
    conn.execute("INSERT INTO session_turn_leases (conversation_id, holder, acquired_at, expires_at) "
                 "VALUES ('TG1', 'pid=1:turn=t1:platform=telegram', ?, ?)", (T0 + 200, T0 + 3800))
    conn.commit()
    conn.close()
    czyt = cz_mod.Czytnik(profile_root, lambda: ["jarvo", "jarvo-lowca", "jarvo-web"], tryb="zapasowy")
    z = OS.Zbieracz(swiat.state / "os-spoczynek.db", dane=swiat.dane, rozmowy_db=swiat.state / "rozmowy.db",
                    kanban_db=swiat.dane / "kanban.db", raporty_db=swiat.state / "raporty.db",
                    telefony=swiat.telefony, omp=OMP, czytnik=czyt,
                    dom=tmp_path,
                    utajnij=lambda t: str(t).replace("sk-tajny", "[ukryte]"), zegar=lambda: swiat.zegar[0])
    return z, czyt, cz_mod, sdb


def test_zbieracz_w_spoczynku_nie_przelicza_zrodel(swiat, tmp_path, monkeypatch):
    """N rund bez zmiany źródeł: zero zbędnych zapytań SQL, otwarć baz źródłowych, czytania JSON, `utajnij`,
    `omp.wpisy` i `dzierzawy_profilu` (w spoczynku działają tylko tanie znaki zmian)."""
    z, czyt, cz_mod, _sdb = _zbieracz_z_czytnikiem(swiat, tmp_path)
    try:
        # Pierwsza runda ładuje wszystkie źródła i otwiera bazę osi
        assert z.zbierz()

        licznik = {"sql_osi": 0, "otwarcia_ro": 0, "selecty_zrodel": 0, "utajnij": 0, "json": 0,
                   "omp_wpisy": 0, "dzierzawy": 0, "glob": 0}
        z._baza().set_trace_callback(lambda _sql: licznik.__setitem__("sql_osi", licznik["sql_osi"] + 1))

        # Śledzimy zapytania SELECT (bez PRAGMA data_version) na stałych połączeniach źródeł oraz nowe otwarcia _ro
        def licz_zrodlo(sql: str) -> None:
            if not sql.strip().upper().startswith("PRAGMA "):
                licznik["selecty_zrodel"] += 1

        for wpis_db in getattr(z, "_zrodla_db", {}).values():
            wpis_db[-1].set_trace_callback(licz_zrodlo)

        oryg_ro = OS._ro

        def sledz_ro(plik):
            licznik["otwarcia_ro"] += 1
            conn = oryg_ro(plik)
            conn.set_trace_callback(licz_zrodlo)
            return conn

        oryg_utajnij = z.utajnij
        oryg_json = OS._czytaj_json
        oryg_wpisy = OMP.wpisy
        oryg_dzierzawy = czyt.dzierzawy_profilu
        oryg_glob = Path.glob

        monkeypatch.setattr(OS, "_ro", sledz_ro)
        monkeypatch.setattr(z, "utajnij", lambda t: (licznik.__setitem__("utajnij", licznik["utajnij"] + 1), oryg_utajnij(t))[1])
        monkeypatch.setattr(OS, "_czytaj_json", lambda p: (licznik.__setitem__("json", licznik["json"] + 1), oryg_json(p))[1])
        monkeypatch.setattr(OMP, "wpisy", lambda *a, **k: (licznik.__setitem__("omp_wpisy", licznik["omp_wpisy"] + 1), oryg_wpisy(*a, **k))[1])
        monkeypatch.setattr(czyt, "dzierzawy_profilu", lambda *a, **k: (licznik.__setitem__("dzierzawy", licznik["dzierzawy"] + 1), oryg_dzierzawy(*a, **k))[1])
        monkeypatch.setattr(Path, "glob", lambda self_p, wzor: (licznik.__setitem__("glob", licznik["glob"] + 1), oryg_glob(self_p, wzor))[1])

        for i in range(1, 6):
            swiat.zegar[0] = T0 + 3700 + i * 5
            assert z.zbierz() == []

        assert licznik == {"sql_osi": 0, "otwarcia_ro": 0, "selecty_zrodel": 0, "utajnij": 0, "json": 0,
                           "omp_wpisy": 0, "dzierzawy": 0, "glob": 0}
    finally:
        z.zamknij()
        czyt.zamknij()
        cz_mod.zamknij_pule()


def test_zbieracz_odswieza_po_zmianie_zrodel_i_uplywie_czasu(swiat, tmp_path, monkeypatch):
    """Po rundach w spoczynku zmiana każdego źródła oraz śmierć procesu tury omp dają świeży wynik
    w następnej rundzie i zdarzenie `flota.os`."""
    z, czyt, cz_mod, sdb = _zbieracz_z_czytnikiem(swiat, tmp_path)
    try:
        assert z.zbierz()
        assert z.zbierz() == []                                              # ciepła pamięć w spoczynku

        # 1. Zmiana w rozmowy.db
        c = sqlite3.connect(swiat.state / "rozmowy.db")
        c.execute("UPDATE przebiegi SET stan = 'gotowe', zakonczony_at = ? WHERE id = 'p1'", (T0 + 3710,))
        c.commit()
        c.close()
        swiat.zegar[0] = T0 + 3715
        zm = {w["id"]: w for w in z.zbierz()}
        assert "p:p1" in zm and zm["p:p1"]["stan"] == "gotowe"

        # 2. Zmiana w kanban.db
        k = sqlite3.connect(swiat.dane / "kanban.db")
        k.execute("UPDATE tasks SET status = 'done', completed_at = ?, result = 'Gotowe' WHERE id = 't1'", (T0 + 3720,))
        k.execute("INSERT INTO task_events (task_id, kind, created_at) VALUES ('t1', 'completed', ?)", (T0 + 3720,))
        k.commit()
        k.close()
        swiat.zegar[0] = T0 + 3725
        zm = {w["id"]: w for w in z.zbierz()}
        assert "k:t1" in zm and zm["k:t1"]["stan"] == "gotowe"

        # 3. Zmiana w raporty.db
        rp = sqlite3.connect(swiat.state / "raporty.db")
        rp.execute("INSERT INTO raporty VALUES ('jarvo/nowy/d', 'jarvo', 'nowy', 'Nowy raport', ?, 'ok', 0)", (T0 + 3730,))
        rp.commit()
        rp.close()
        swiat.zegar[0] = T0 + 3735
        zm = {w["id"]: w for w in z.zbierz()}
        assert "r:jarvo/nowy/d" in zm

        # 4. Nowy plik omp w zrobione/
        _zapisz_json(swiat.sk / "zrobione" / "20261128-110200-502.json", {
            "nazwa": "Operator", "tekst": "Nowe zadanie omp", "czas": "2026-11-28 11:02:00",
            "sekundy": 10, "tura": "20261128-110205-dddddd", "odpowiedz": "Zrobione"})
        swiat.zegar[0] = T0 + 3740
        zm = {w["id"]: w for w in z.zbierz()}
        assert "o:op:20261128-110200-502" in zm

        # 5. Zmiana telefon-zadania.json (nowy zasób dla otwartego przebiegu p6 z kluczem sesja:S2)
        _zapisz_json(swiat.telefony, {"first": {"klucz": "sesja:S2", "t": T0 + 3745}})
        swiat.zegar[0] = T0 + 3750
        zm = {w["id"]: w for w in z.zbierz()}
        assert "p:p6" in zm and "telefon:first" in zm["p:p6"]["zasoby"]

        # 6. Śmierć procesu tury omp BEZ zmiany stan.json (i usunięcie pliku z nowe/)
        (swiat.sk / "nowe" / "20261128-110000-500.json").unlink()
        monkeypatch.setattr(OMP, "zyje", lambda _pid: False)
        swiat.zegar[0] = T0 + 3810
        zm = {w["id"]: w for w in z.zbierz()}
        assert "o:op:20261128-110000-500" in zm and zm["o:op:20261128-110000-500"]["stan"] == "przerwane"
    finally:
        z.zamknij()
        czyt.zamknij()
        cz_mod.zamknij_pule()
