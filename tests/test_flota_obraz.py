"""Oś floty: praca w toku, kolejka i obraz „teraz” (hq/plugin/os_floty.py, hq/plugin/flota_obraz.py) na prawdziwych bazach
panelu w tmp: ostatnie zlecenie właściciela, meldunki programów, podagenci i prace w tle, model jak pod rozmową, kto
i od kiedy zajmuje maszyny, trasa GET /flota/teraz i blok przed turą."""
from __future__ import annotations

import json
import os
import sqlite3
import subprocess
import sys
import time
import types
from datetime import datetime, timezone

import pytest
from conftest import load_script

OS = load_script("hq/plugin/os_floty.py", "jarvo_hq_os_floty")
OBR = load_script("hq/plugin/flota_obraz.py", "jarvo_test_flota_obraz")
ROZ = load_script("hq/plugin/rozmowy.py", "jarvo_test_obraz_rozmowy")
RAP = load_script("hq/plugin/raporty.py", "jarvo_test_obraz_raporty")
OMP = load_script("hq/plugin/omp_sesje.py", "jarvo_test_obraz_omp")
TERAZ = load_script("wiedza/plugin/flota_teraz.py", "jarvo_test_obraz_blok")
T = 1_798_052_100.0


def _a(nazwa, od, klucz="op"):
    return OS.id_podagenta(klucz, nazwa, od)


class Swiat:
    def __init__(self, tmp):
        self.tmp, self.dane = tmp, tmp / "dane"
        self.jarvo = self.dane / "jarvo"
        self.state = self.jarvo / "state"
        self.db = ROZ.Rozmowy(self.state / "rozmowy.db")
        self.db.migruj()
        self.c = sqlite3.connect(self.state / "rozmowy.db", isolation_level=None)
        self.zegar = [T + 5000]
        self.nr = 0
        for w in ("w", "v", "u"):
            self.watek(w)
        self.z = self.zbieracz()

    def zbieracz(self):
        return OS.Zbieracz(self.state / "os-floty.db", dane=self.dane, rozmowy_db=self.state / "rozmowy.db",
                           kanban_db=self.dane / "kanban.db", raporty_db=self.state / "raporty.db",
                           telefony=self.tmp / "telefony.json", omp=OMP, dom=self.tmp, zegar=lambda: self.zegar[0])

    def watek(self, id_, rozmowca=None):
        self.c.execute("INSERT INTO watki (id, utworzony_at, aktywnosc_at, rozmowca) VALUES (?, ?, ?, ?)", (id_, T, T, rozmowca))

    def wiadomosc(self, id_, tekst, t, stan="gotowe", koniec=None, agent="jarvo", watek="w", dane="{}", **pola):
        self.nr += 1
        self.c.execute("INSERT INTO wpisy (id, watek_id, seq, rodzaj, tekst, dane, utworzony_at) VALUES (?, ?, ?, 'wlasciciel', "
                       "?, ?, ?)", (id_, watek, self.nr, tekst, dane, T + t))
        d = {"id": id_, "watek_id": watek, "wpis_id": id_, "agent": agent, "lancuch_id": id_, "stan": stan, "idem": id_,
             "utworzony_at": T + t, "zakonczony_at": T + koniec if koniec else None,
             "zaplecze": "omp" if agent.startswith("s:") else "hermes", **pola}
        self.c.execute(f"INSERT INTO przebiegi ({', '.join(d)}) VALUES ({', '.join('?' * len(d))})", list(d.values()))

    def ustaw(self, id_, **pola):
        self.c.execute(f"UPDATE przebiegi SET {', '.join(k + ' = ?' for k in pola)} WHERE id = ?", (*pola.values(), id_))

    def os(self, t):
        self.zegar[0] = T + t
        self.z.zbierz()
        c = sqlite3.connect(self.state / "os-floty.db")
        c.row_factory = sqlite3.Row
        try:
            return {r["id"]: dict(r) for r in c.execute("SELECT * FROM zadania")}
        finally:
            c.close()

    def stany(self, t):
        return {k: (w["stan"], w["koniec_at"] - T if w["koniec_at"] else None) for k, w in self.os(t).items()}

    def sesja_omp(self, model="claude-fable-5-2"):
        for k in ("konfig",):
            (self.jarvo / k).mkdir(parents=True, exist_ok=True)
        (self.tmp / "op" / "sesje").mkdir(parents=True, exist_ok=True)
        (self.jarvo / "konfig" / "sesje.json").write_text(json.dumps({"op": {
            "nazwa": "Operator", "skrzynka": str(self.tmp / "op" / "skrzynka"),
            "panel": {"zaplecze": "omp", "sesje": str(self.tmp / "op" / "sesje"), "sesja": "01a13b13-14db"}}}), encoding="utf-8")
        (self.tmp / "op" / "sesje" / "1_01a13b13-14db.jsonl").write_text(json.dumps({
            "type": "message", "timestamp": "2026-12-27T01:00:00Z", "message": {
                "role": "assistant", "provider": "anthropic", "model": model,
                "usage": {"input": 5, "output": 1, "cost": {"total": 0.1}}}}) + "\n", encoding="utf-8")


@pytest.fixture
def s(tmp_path):
    x = Swiat(tmp_path)
    yield x
    x.z.zamknij()
    x.c.close()
    x.db.zamknij()


# ------------------------------------------------------------------------------------------------ oś: praca i kolejka

def test_w_turze_omp_w_toku_jest_ostatnia_wiadomosc(s):
    """24.12: wiadomość z 02:12 wisiała „w toku” cały dzień, a najnowsza, nad którą sesja pracowała, była „gotowa”."""
    s.wiadomosc("a", "pierwsza wiadomość", 100, "pracuje", agent="s:op")
    assert s.stany(110) == {"p:a": ("w_toku", None)}
    s.wiadomosc("b", "druga wiadomość", 200, "wlaczony", 201, "s:op", dopisany_do="a")
    s.wiadomosc("q", "trzecia, jeszcze w skrzynce", 250, "przyjety", agent="s:op", powod="kolejka")
    s.wiadomosc("m", "[Automat Operatora, nie JARO] ok", 260, "wlaczony", 261, "s:op", dopisany_do="a")
    assert s.stany(262) == {"p:a": ("gotowe", 200.0), "p:b": ("w_toku", None), "p:q": ("czeka", None),
                            "p:m": ("gotowe", 261.0)}
    # restart panelu niczego nie cofa
    s.z.zamknij()
    s.z = s.zbieracz()
    assert s.stany(263)["p:b"] == ("w_toku", None)
    s.ustaw("a", stan="gotowe", zakonczony_at=T + 900)
    s.ustaw("q", stan="pracuje")
    # Czas zakończenia tury, nie czas następnego odświeżenia Osi.
    assert s.stany(901) == {"p:a": ("gotowe", 200.0), "p:b": ("gotowe", 900.0), "p:q": ("w_toku", None),
                            "p:m": ("gotowe", 261.0)}


@pytest.mark.parametrize("kolumna,tekst", [(True, "policz ceny"), (False, "check the prices")])
def test_starsza_kolejka_nie_przejmuje_dopisku_z_poprzedniej_tury(s, kolumna, tekst):
    s.sesja_omp()
    _teraz(s)
    s.wiadomosc("a", "budowa", 100, "pracuje", agent="s:op")
    s.wiadomosc("q", tekst, 250, "przyjety", agent="s:op", powod="kolejka")
    pola = {"dopisany_do": "a"} if kolumna else {"dane": json.dumps({"dopisane_do": "a"})}
    s.wiadomosc("d", "sprawdź też dziennik ostatniego uruchomienia", 260, "wlaczony", 261, "s:op", **pola)
    assert s.stany(270) == {"p:a": ("gotowe", 260), "p:d": ("w_toku", None), "p:q": ("czeka", None)}
    s.ustaw("a", stan="gotowe", zakonczony_at=T + 900)
    s.ustaw("q", stan="pracuje")
    praca = _runda(s, 901)[1]["s:op"]
    assert s.stany(902) == {"p:a": ("gotowe", 260), "p:d": ("gotowe", 900), "p:q": ("w_toku", None)}
    assert (praca["zadanie"], praca["opis"]) == ("p:q", tekst)


@pytest.mark.parametrize("meldunek", ["[Aktualizacje, nie właściciel] Sprawdź", "[Updates, not the owner] Check"])
@pytest.mark.parametrize("anulowane", [False, True])
def test_automat_pomija_kolejke_i_anulowane(s, meldunek, anulowane):
    s.wiadomosc("q", "rano", 100, "kolejka")
    if anulowane:
        s.wiadomosc("x", "odwołane", 29900, "anulowane", 29950)
    s.wiadomosc("m", meldunek, 30000, "pracuje")
    assert s.stany(30100)["p:q"] == ("czeka", None)
    assert [w["opis"] for w in s.z.otwarte()] == [meldunek]


def test_kolejka_i_odlozone_zadanie_czekaja(s):
    s.wiadomosc("a", "zrób stronę", 100, "kolejka")
    s.wiadomosc("b", "za trwającą turą", 101, "czeka_na_ture", watek="v")
    k = sqlite3.connect(s.dane / "kanban.db")
    k.executescript("""
        CREATE TABLE tasks (id TEXT PRIMARY KEY, title TEXT, body TEXT, assignee TEXT, status TEXT, created_by TEXT,
          created_at INTEGER, completed_at INTEGER, result TEXT, session_id TEXT, model_override TEXT);
        CREATE TABLE task_links (parent_id TEXT, child_id TEXT);
        CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, outcome TEXT, summary TEXT, error TEXT, ended_at INTEGER);
        CREATE TABLE task_events (id INTEGER PRIMARY KEY, task_id TEXT, created_at INTEGER);""")
    for i, (stan, sesja) in enumerate((("scheduled", None), ("todo", None), ("ready", None), ("running", None),
                                       ("running", "jarvo_wp_" + "0" * 21 + "_jarvo"), ("running", "po-kompresji"))):
        k.execute("INSERT INTO tasks (id, title, assignee, status, created_at, session_id) VALUES (?, 'x', 'jarvo-web', ?, ?, ?)",
                  (f"t_{i}", stan, T + 110 + i, sesja))
    k.execute("INSERT INTO task_events (task_id, created_at) VALUES ('t_0', 1)")
    k.commit()
    k.close()
    # rozmowa próbna (także jej zadanie z sesji po kompresji) nie zostawia śladu na osi
    s.watek("wp_" + "0" * 21)
    s.wiadomosc("x", "próba", 120, "pracuje", watek="wp_" + "0" * 21)
    s.c.execute("INSERT INTO sesje (agent, sesja_id, watek_id, dodana_at) VALUES ('jarvo', 'po-kompresji', ?, ?)",
                ("wp_" + "0" * 21, T))
    assert {k: v[0] for k, v in s.stany(200).items()} == {
        "p:a": "czeka", "p:b": "czeka", "k:t_0": "czeka", "k:t_1": "czeka", "k:t_2": "czeka", "k:t_3": "w_toku"}
    # kolejka z wczoraj zostaje na dzisiejszym widoku, a w innym dniu jej nie ma
    jutro = T + 86400
    assert {z["id"] for z in OS.lista(s.z.plik, teraz=jutro)["zadania"]} >= {"p:a", "k:t_3"}
    assert "p:a" not in {z["id"] for z in OS.lista(s.z.plik, "2020-01-01", teraz=jutro)["zadania"]}

    k = sqlite3.connect(s.dane / "kanban.db", isolation_level=None)
    k.execute("UPDATE tasks SET model_override = 'opus' WHERE id = 't_3'")
    _teraz(s)
    assert _runda(s, 210)[1]["karta:t_3"]["model"] == "opus"
    k.execute("DELETE FROM tasks WHERE id IN ('t_3', 't_0')")
    k.close()
    assert "karta:t_3" not in _runda(s, 220)[1]
    stany = s.stany(221)
    assert stany["k:t_3"] == stany["k:t_0"] == ("przerwane", 220)
    z = OBR._obok("flota_zuzycie")
    zostal = z.Zuzycie(0.2, procesy=[{"pid": 78, "polecenie": "render", "cpu": 0.2, "pamiec": 0}])
    _teraz(s, pomiar=z.Obraz(rdzenie=4, zajete=0.4, prace={"karta:t_3": zostal, "karta:t_obca": zostal}))
    prace = _runda(s, 230)[1]
    assert prace["karta:t_3"]["agent"] == "jarvo-web" and prace["karta:t_obca"]["agent"] == ""


def test_usunieta_rozmowa_zamyka_wpis(s):
    s.wiadomosc("a", "zrób", 100, "pracuje")
    s.os(110)
    s.c.execute("DELETE FROM przebiegi WHERE id = 'a'")
    assert s.stany(120) == {"p:a": ("przerwane", 120.0)}


def test_zleceniem_jest_dopisek_a_nie_wklejony_cytat(s):
    s.wiadomosc("a", "Proponuję zwrot. przetłumacz to", 100, "pracuje", watek="w",
                dane=json.dumps({"cytaty": [{"od": 0, "do": 16}], "wlasne": "przetłumacz to"}))
    s.wiadomosc("b", "Proponuję zwrot.", 101, "pracuje", watek="v", dane=json.dumps({"wlasne": ""}))
    s.wiadomosc("c", "> Proponuję zwrot.\n> Jutro.\n\na co z ceną?", 102, "pracuje", watek="u")
    s.os(110)
    assert [w["opis"] for w in s.z.otwarte()] == ["przetłumacz to", "Proponuję zwrot.", "a co z ceną?"]


def test_cytat_zostaje_w_tresci_i_w_szukaniu(s):
    mail = "Dzień dobry, faktura FV/2026/99 do zapłaty. przetłumacz to"
    s.wiadomosc("a", mail, 100, koniec=120, dane=json.dumps({"wlasne": "przetłumacz to"}))
    w = s.os(130)["p:a"]
    assert (w["tytul"], w["wlasne"], w["prompt"]) == ("przetłumacz to", "przetłumacz to", mail)
    assert OS.wpis(s.z.plik, "p:a")["prompt"] == mail
    t = OS.szukaj(s.z.plik, "FV/2026/99")["zadania"]
    assert [z["id"] for z in t] == ["p:a"] and "FV/2026/99" in t[0]["trafienie"]["tekst"]
    # wiadomość do sesji omp spoza panelu
    s.sesja_omp()
    nowe = s.tmp / "op" / "skrzynka" / "nowe"
    nowe.mkdir(parents=True)
    tresc = "> Proponuję zwrot.\n> Jutro.\n\na co z ceną?"
    (nowe / "20261227-100000-7.json").write_text(json.dumps({"nazwa": "Operator", "tekst": tresc, "message_id": "7",
                                                             "czas": "2026-12-27 10:00:00"}), encoding="utf-8")
    w = s.os(140)["o:op:20261227-100000-7"]
    assert (w["tytul"], w["wlasne"], w["prompt"], w["zlecil"]) == ("a co z ceną?", "a co z ceną?", tresc, "JARO")
    assert w["stan"] == "czeka"
    # Skrzynka zna dokładną partię. Sekunda różnicy nie znaczy, że wzięła nowy plik.
    stan = nowe.parent / "stan.json"
    tura = {"id": "t", "pid": os.getpid(), "start": w["start_at"] - 1, "pliki": ["inny.json"]}
    stan.write_text(json.dumps({"tura": tura}), encoding="utf-8")
    assert s.os(150)[w["id"]]["stan"] == "czeka"
    tura["pliki"].append("20261227-100000-7.json")
    stan.write_text(json.dumps({"tura": tura}), encoding="utf-8")
    assert s.os(160)[w["id"]]["stan"] == "w_toku"
    (s.jarvo / "konfig" / "sesje.json").write_text("{}", encoding="utf-8")
    assert s.stany(170)[w["id"]] == ("przerwane", 170)


@pytest.mark.parametrize("tekst", ["Od Jarva: sprawdź", "From Jarvo: please check"])
def test_przekaz_od_jarva_w_obu_jezykach(s, tekst):
    s.sesja_omp()
    nowe = s.tmp / "op" / "skrzynka" / "nowe"
    nowe.mkdir(parents=True)
    (nowe / "20261227-100000-x.json").write_text(json.dumps({"nazwa": "Operator", "tekst": tekst, "zrodlo": "operator",
                                                             "czas": "2026-12-27 10:00:00"}), encoding="utf-8")
    assert s.os(140)["o:op:20261227-100000-x"]["zlecil"] == "jarvo"


def test_automat_nie_bierze_opisu_z_innej_rozmowy(s):
    s.wiadomosc("a", "kup prezent", 100, koniec=220, watek="v")
    s.wiadomosc("b", "[Strażnik CPU serwera, nie właściciel] Zatrzymaj", 300, "pracuje", watek="w")
    s.os(310)
    assert [w["opis"] for w in s.z.otwarte()] == ["[Strażnik CPU serwera, nie właściciel] Zatrzymaj"]


def test_dluga_tura_wlasciciela_przed_meldunkiem_nie_jest_przerwa(s):
    """Zlecenie trwało 40 min, w środku był krótki meldunek; następny przyszedł 5 min po końcu tury."""
    s.wiadomosc("a", "napraw audyt kodu", 0, koniec=2400, agent="s:op", watek="v")
    s.wiadomosc("m", "[Automat Operatora, nie JARO] ok", 300, koniec=300, agent="s:op", watek="v")
    s.wiadomosc("n", "[Automat Operatora, nie JARO] gotowe", 2700, "pracuje", agent="s:op", watek="v")
    s.os(2710)
    assert [w["opis"] for w in s.z.otwarte()] == ["napraw audyt kodu"]


def test_po_wiadomosci_automatu_zostaje_zlecenie_wlasciciela(s):
    """27.12: Oś pokazywała jako pracę Operatora „[Automat Operatora, nie JARO] Limit podagentów…”."""
    s.wiadomosc("a", "napraw audyt kodu", 100, koniec=200, agent="s:op", watek="v")
    s.wiadomosc("a2", "  ", 201, koniec=201, agent="s:op", watek="v")
    s.wiadomosc("b", "[Automat Operatora, nie JARO] Limit podagentów", 900, "pracuje", agent="s:op", watek="v")
    s.wiadomosc("c", "[Strażnik CPU serwera, nie właściciel] Zatrzymaj", 903, "pracuje", watek="w")
    s.wiadomosc("d", "[Operator] sprawdź wynik", 906, "pracuje", agent="jarvo-web", watek="u")
    w = s.os(1000)
    assert [w[f"p:{x}"]["zlecil"] for x in "abcd"] == ["JARO", "Automat Operatora", "Strażnik CPU serwera", "Operator"]
    otwarte = s.z.otwarte()
    assert [(w["opis"], w["wlasciciela"]) for w in otwarte] == [
        ("napraw audyt kodu", False), ("[Strażnik CPU serwera, nie właściciel] Zatrzymaj", False),
        ("[Operator] sprawdź wynik", False)]


def test_automat_po_przerwie_ma_wlasny_opis(s):
    s.wiadomosc("a", "przygotuj ofertę", 100, koniec=200)
    s.wiadomosc("b", "[Aktualizacje, nie właściciel] Rozstrzygnij sam", 30000, "pracuje")
    s.os(30100)
    assert [w["opis"] for w in s.z.otwarte()] == ["[Aktualizacje, nie właściciel] Rozstrzygnij sam"]


def test_nadawcy_w_starej_bazie_poprawieni_raz(s):
    s.wiadomosc("a", "[Strażnik CPU serwera, nie właściciel] Zatrzymaj", 100, koniec=101)
    s.wiadomosc("b", "[do Oli] cześć", 102, koniec=103)
    s.os(110)
    s.z._baza().execute("UPDATE zadania SET zlecil = 'JARO'")
    s.z._baza().execute("DELETE FROM stan WHERE klucz = 'nadawcy'")
    s.z._baza().commit()
    s.z.zamknij()
    s.z = s.zbieracz()
    assert [w["zlecil"] for w in s.os(120).values()] == ["Strażnik CPU serwera", "JARO"]


def test_dluga_rutyna_jest_w_toku_a_raport_zamyka_ten_sam_wpis(s):
    cron = s.dane / "profiles" / "jarvo" / "cron"
    cron.mkdir(parents=True)
    (cron / "jobs.json").write_text(json.dumps({"jobs": [{"id": "dm", "name": "Sprawdź DM", "prompt": "Sprawdź odpowiedź.",
        "model": "kimi-k3", "origin": {"platform": "api_server", "chat_id": "S"}}]}), encoding="utf-8")
    s.c.execute("INSERT INTO sesje (agent, sesja_id, watek_id, dodana_at) VALUES ('jarvo-web', 'S', 'u', ?)", (T,))
    s.c.execute("INSERT INTO sesje (agent, sesja_id, watek_id, dodana_at) VALUES ('jarvo', 'S', 'v', ?)", (T,))
    db = sqlite3.connect(cron / "executions.db", isolation_level=None)
    db.execute("CREATE TABLE executions (id TEXT PRIMARY KEY, job_id TEXT, status TEXT, claimed_at TEXT, started_at TEXT, "
               "finished_at TEXT)")

    def wykonanie(id_, stan, start, koniec=None):
        iso = lambda t: datetime.fromtimestamp(T + t, timezone.utc).isoformat() if t is not None else None  # noqa: E731
        db.execute("INSERT OR REPLACE INTO executions VALUES (?, 'dm', ?, ?, ?, ?)", (id_, stan, iso(start), iso(start), iso(koniec)))
    wykonanie("e1", "running", 0)
    assert s.os(299) == {}
    w = s.os(300)["w:e1"]
    assert (w["tytul"], w["stan"], w["start_at"], w["watek_id"]) == ("Sprawdź DM", "w_toku", T, "v")
    assert s.z.model_pracy({**w}) == "kimi-k3"
    wykonanie("e1", "completed", 0, 400)
    assert s.stany(410) == {"w:e1": ("w_toku", None)}                   # raport trafia do archiwum chwilę po końcu
    rap = sqlite3.connect(s.state / "raporty.db", isolation_level=None)
    rap.executescript(RAP.SCHEMAT)
    kolumny = [r[1] for r in rap.execute("PRAGMA table_info(raporty)")]
    d = {"id": "jarvo/dm/x", "profil": "jarvo", "rodzaj": "dm", "nazwa": "Sprawdź DM", "ts": T + 401, "tekst": "Odpisał.",
         "blad": 0}
    d = {k: v for k, v in d.items() if k in kolumny}
    rap.execute(f"INSERT INTO raporty ({', '.join(d)}) VALUES ({', '.join('?' * len(d))})", list(d.values()))
    w = s.os(420)
    assert list(w) == ["w:e1"]
    assert (w["w:e1"]["watek_id"], w["w:e1"]["prompt"]) == ("v", "Sprawdź odpowiedź.")
    assert (w["w:e1"]["stan"], w["w:e1"]["start_at"], w["w:e1"]["koniec_at"], w["w:e1"]["wynik"]) == ("gotowe", T, T + 401, "Odpisał.")
    wykonanie("e1", "running", 0)                                      # spóźniony stan nie otwiera skończonego wpisu
    assert s.stany(430) == {"w:e1": ("gotowe", 401.0)}
    wykonanie("e1", "completed", 0, 400)
    wykonanie("e2", "running", 1000)
    assert s.stany(1400)["w:e2"] == ("w_toku", None)
    wykonanie("e2", "failed", 1000, 1500)
    assert s.stany(1700)["w:e2"] == ("blad", 1500.0)
    rap.close()
    db.close()


class Harmonogram:
    """Księga wykonań i archiwum raportów Hermesa jednego profilu."""

    def __init__(self, s, profil="jarvo"):
        self.s, self.profil = s, profil
        cron = s.dane / "profiles" / profil / "cron"
        cron.mkdir(parents=True)
        self.db = sqlite3.connect(cron / "executions.db", isolation_level=None)
        self.db.execute("CREATE TABLE executions (id TEXT PRIMARY KEY, job_id TEXT, status TEXT, claimed_at TEXT, "
                        "started_at TEXT, finished_at TEXT)")
        self.rap = sqlite3.connect(s.state / "raporty.db", isolation_level=None)
        self.rap.executescript(RAP.SCHEMAT)

    def bieg(self, id_, start, koniec=None, stan=None, zadanie="dm"):
        def iso(t):
            return datetime.fromtimestamp(T + t, timezone.utc).isoformat() if t is not None else None
        self.db.execute("INSERT OR REPLACE INTO executions VALUES (?, ?, ?, ?, ?, ?)",
                        (id_, zadanie, stan or ("completed" if koniec else "running"), iso(start), iso(start), iso(koniec)))

    def raport(self, plik, t, tekst, zadanie="dm"):
        self.rap.execute("INSERT INTO raporty (id, profil, rodzaj, nazwa, ts, tekst, blad) VALUES (?, ?, ?, 'DM', ?, ?, 0)",
                         (f"{self.profil}/{zadanie}/{plik}", self.profil, zadanie, T + t, tekst))

    def zamknij(self):
        self.db.close()
        self.rap.close()


@pytest.fixture
def h(s):
    x = Harmonogram(s)
    yield x
    x.zamknij()


def _skrot(w):
    return {k: (x["stan"], x["start_at"] - T, x["koniec_at"] and x["koniec_at"] - T, x["wynik"]) for k, x in w.items()}


@pytest.mark.parametrize("stan", ["completed", "cancelled"])
def test_raport_pozniejszego_biegu_nie_nadpisuje_cichego(s, h, stan):
    """10:00 rutyna trwa 6 minut i milczy; 14:00 ten sam bieg w 15 sekund oddaje raport."""
    h.bieg("e1", 0)
    s.os(301)
    h.bieg("e1", 0, 360, stan)
    cichy = {"w:e1": ("gotowe" if stan == "completed" else "przerwane", 0, 360, "")}
    assert _skrot(s.os(500)) == cichy
    h.bieg("e2", 14400, 14415)
    h.raport("2026-12-23_14-00-14", 14414.5, "Odpisał.")
    assert _skrot(s.os(14420)) == {**cichy, "r:jarvo/dm/2026-12-23_14-00-14": ("gotowe", 14414.5, 14414.5, "Odpisał.")}


def test_raport_krotkiego_biegu_obok_dlugiego_tej_samej_rutyny(s, h):
    """Długi bieg trwa, a ta sama rutyna uruchomiona ręcznie obok kończy się po 15 s: każdy raport trafia do swojego."""
    h.bieg("dlugi", 0)
    s.os(301)
    h.bieg("krotki", 600, 615)
    h.raport("b", 614, "krótki")
    w = _skrot(s.os(620))
    assert w["w:dlugi"] == ("w_toku", 0, None, "") and w["r:jarvo/dm/b"][3] == "krótki"
    h.bieg("dlugi", 0, 900)
    h.raport("a", 899, "długi")
    w = _skrot(s.os(905))
    assert w["w:dlugi"] == ("gotowe", 0, 899, "długi") and set(w) == {"w:dlugi", "r:jarvo/dm/b"}


def test_dwa_dlugie_biegi_naraz_nie_zamieniaja_raportow(s, h):
    h.bieg("e1", 0)
    h.bieg("e2", 60)
    s.os(400)
    h.bieg("e1", 0, 500)                                  # starszy kończy pierwszy, a nowszy pracuje dalej
    h.raport("x", 499, "pierwszy")
    assert _skrot(s.os(505)) == {"w:e1": ("gotowe", 0, 499, "pierwszy"), "w:e2": ("w_toku", 60, None, "")}
    h.bieg("e3", 520)
    s.os(850)
    h.raport("y", 900, "nie wiadomo czyj")                   # e2 i e3 jeszcze trwają: raport ma własny wpis
    w = _skrot(s.os(901))
    assert w["w:e2"][0] == w["w:e3"][0] == "w_toku" and w["r:jarvo/dm/y"][3] == "nie wiadomo czyj"


def test_raport_z_numerem_wykonania_i_ten_sam_numer_zadania_w_innym_profilu(s, h):
    h.bieg("e1", 0)
    s.os(301)
    h.rap.execute("INSERT INTO raporty (id, profil, rodzaj, nazwa, ts, tekst, blad) VALUES "
                  "('jarvo-web/dm/z', 'jarvo-web', 'dm', 'DM', ?, 'cudzy', 0)", (T + 310,))
    h.raport("nie-ruszylo-1798052100", 311, "Termin minął.")
    w = _skrot(s.os(320))
    assert w["w:e1"] == ("w_toku", 0, None, "") and set(w) == {"w:e1", "r:jarvo-web/dm/z", "r:jarvo/dm/nie-ruszylo-1798052100"}
    h.bieg("e1", 0, 400, "failed")
    s.os(600)
    h.raport("e1", 7000, "Praca się przerwała.")             # wiadomość o zgubionym wyniku wymienia wykonanie
    assert _skrot(s.os(7010))["w:e1"] == ("blad", 0, 400, "Praca się przerwała.")


def test_znikniecie_profilu_konczy_rutyne_ale_blad_ksiegi_nie(s, h):
    h.bieg("e1", 0)
    assert s.stany(301)["w:e1"] == ("w_toku", None)
    h.db.execute("ALTER TABLE executions RENAME TO uszkodzone")
    assert s.stany(400)["w:e1"] == ("w_toku", None)
    h.db.close()
    s.z.zamknij()
    (s.dane / "profiles" / "jarvo").rename(s.tmp / "poza_profilami")
    assert s.stany(500)["w:e1"] == ("przerwane", 500)


def test_podagenci_o_tej_samej_nazwie_maja_osobne_wpisy(s):
    """Ta sama nazwa w tej samej sekundzie: kolejny bieg w sesji i podagent innej sesji nie nadpisują wpisu."""
    fastapi = pytest.importorskip("fastapi")
    from fastapi.testclient import TestClient
    s.z.prace = {"op": [{"nazwa": "Explore", "opis": "kod", "stan": "gotowe", "wynik": "pierwszy", "od": T + 10.1, "koniec": T + 10.3}],
                 "kernel": [{"nazwa": "Explore", "opis": "dysk", "stan": "pracuje", "od": T + 10.1}]}
    s.os(11)
    s.z.prace = {"op": [{"nazwa": "Explore", "opis": "testy", "stan": "pracuje", "od": T + 10.6},
                        {"nazwa": "Klucz [ukryte] ż", "stan": "pracuje", "od": T + 10.6},
                        {"nazwa": "Klucz [ukryte] ź", "stan": "pracuje", "od": T + 10.6}]}
    w = s.os(16)
    assert sorted((x["agent"], x["tytul"], x["stan"], x["wynik"]) for x in w.values()) == [
        ("kernel", "Explore: dysk", "w_toku", ""), ("op", "Explore: kod", "gotowe", "pierwszy"), ("op", "Explore: testy", "w_toku", ""),
        ("op", "Klucz [ukryte] ź", "w_toku", ""), ("op", "Klucz [ukryte] ż", "w_toku", "")]
    router, app = fastapi.APIRouter(), fastapi.FastAPI()
    OS.dolacz(router, plik=s.z.plik)
    app.include_router(router)
    k = TestClient(app)
    for id_, x in w.items():
        assert k.get(f"/flota/os/{id_}").json()["zadanie"]["tytul"] == x["tytul"]


def test_bieg_zapisany_przed_aktualizacja_ma_dalej_jeden_wpis(s):
    p = {"nazwa": "Render", "opis": "film", "stan": "pracuje", "od": T + 100.25}
    s.z.prace = {"op": [p]}
    s.os(110)
    dawny = f"a:op:Render:{int(T + 100)}"
    s.z._baza().execute("UPDATE zadania SET id = ?", (dawny,))
    s.z._baza().commit()
    s.z.prace = {"op": [{**p, "stan": "gotowe", "koniec": T + 150, "wynik": "jest"}]}
    assert [(x["id"], x["stan"], x["wynik"]) for x in s.os(151).values()] == [(dawny, "gotowe", "jest")]


def test_lista_bez_opisu_nie_kasuje_opisu(s):
    p = {"nazwa": "Render", "opis": "film", "stan": "pracuje", "od": T + 100}
    s.z.prace = {"op": [p]}
    s.os(110)
    s.z.prace = {"op": [{**p, "opis": "", "stan": "gotowe", "koniec": T + 120}]}
    assert [(x["tytul"], x["stan"]) for x in s.os(121).values()] == [("Render: film", "gotowe")]


def test_temat_sesji_opisuje_tylko_jej_wiadomosci(s):
    s.wiadomosc("a", "Zrób przegląd wszystkich zmian w briefach", 100, "pracuje", agent="s:op")
    s.wiadomosc("h", "policz ceny", 101, "pracuje", agent="op", watek="v", sesja_id="S")     # agent Hermesa o tej samej nazwie
    s.z.prace = {"op": [{"nazwa": "Recenzent", "opis": "sprawdź os_floty.py", "stan": "pracuje", "od": T + 110},
                        {"id": "p:7:1:120", "nazwa": "pytest", "opis": "testy osi", "stan": "pracuje", "od": T + 120}]}
    s.os(130)
    s.wiadomosc("m", "[Automat Operatora, nie JARO] ok", 131, "wlaczony", 132, "s:op", dopisany_do="a")
    s.os(140)
    assert [w["opis"] for w in s.z.otwarte()] == ["Zrób przegląd wszystkich zmian w briefach", "policz ceny",
                                                 "Recenzent: sprawdź os_floty.py", "pytest: testy osi"]
    s.sesja_omp()
    _teraz(s)
    p = _runda(s, 150)[1]
    assert (p["s:op"]["opis"], p["sesja:S"]["opis"]) == ("Zrób przegląd wszystkich zmian w briefach", "policz ceny")


def test_podagent_i_praca_w_tle_maja_wpis_od_startu_do_konca(s):
    def prace(stan, **kw):
        return {"op": [{"nazwa": "Render", "opis": "film", "stan": stan, "od": T + 100, "koniec": T + 180,
                        "zasoby": ["flota-02", "model:opus"], **kw},
                       {"id": "p:7:1:120", "nazwa": "budowa", "stan": "pracuje", "od": T + 120}]}
    s.z.prace = prace("pracuje", kroki=1)
    s.os(130)
    zmieniono = s.os(131)[_a("Render", T + 100)]["zmieniono_at"]
    s.z.prace = prace("pracuje", kroki=9)
    assert s.os(140)[_a("Render", T + 100)]["zmieniono_at"] == zmieniono      # sam licznik kroków to nie zmiana
    s.z.prace = prace("gotowe", wynik="Film gotowy")
    w = s.os(190)
    r, b = w[_a("Render", T + 100)], w["b:op:p:7:1:120"]
    assert (r["tytul"], r["stan"], r["koniec_at"], r["wynik"], json.loads(r["zasoby"])) == (
        "Render: film", "gotowe", T + 180, "Film gotowy", ["flota-02", "model:opus"])
    assert b["stan"] == "w_toku" and OS.ID_RE.match(r["id"]) and OS.ID_RE.match(b["id"])
    assert s.os(195)["b:op:p:7:1:120"]["stan"] == "w_toku"              # runda bez listy niczego nie zamyka
    s.z.prace = {"inna": []}
    assert s.os(197)["b:op:p:7:1:120"]["stan"] == "w_toku"              # ani lista innej sesji
    s.z.prace = {"op": []}
    b = s.os(200)["b:op:p:7:1:120"]
    assert b["stan"] == "nieznany" and "wyniku nie znam" in b["wynik"]   # koniec bez wyniku nie udaje powodzenia
    for t in (210, 220):                                                # ani nie zaniża zwykłego czasu udanych biegów
        s.z.prace = {"op": [{"id": f"p:7:1:{t}", "nazwa": "budowa", "stan": "pracuje", "od": T + t}]}
        s.os(t)
        s.z.prace = {"op": []}
        s.os(t + 2)
    assert s.z.zwykle_trwa("budowa") is None
    user = s.jarvo / "knowledge" / "user"
    user.mkdir(parents=True)
    (user / "USER.md").write_text("- Język: angielski: pisz po angielsku\n", encoding="utf-8")
    s.z.prace = {"op": [{"id": "p:8:1:230", "nazwa": "render", "stan": "pracuje", "od": T + 230}]}
    s.os(231)
    s.z.prace = {"op": []}
    assert s.os(235)["b:op:p:8:1:230"]["wynik"] == "The program ended; its result is unknown."
    s.z.prace = {"op": [{"nazwa": "Audyt", "stan": "pracuje", "od": T + 300, "zasoby": ["model:opus"]}]}
    s.os(310)
    s.z.prace = {"op": []}
    assert s.os(320)[_a("Audyt", T + 300)]["stan"] == "przerwane"


# ------------------------------------------------------------------------------------------------ obraz „teraz”

def _teraz(s, prace=None, pomiar=None, model="deepseek/deepseek-v4.1-flash"):
    (s.dane / "profiles" / "jarvo").mkdir(parents=True, exist_ok=True)
    (s.dane / "profiles" / "jarvo" / "config.yaml").write_text("model: x\n", encoding="utf-8")
    t = OBR.Teraz(s.jarvo, profile=s.dane / "profiles", model_profilu=lambda _a: model, zegar=lambda: s.zegar[0],
                  utajnij=lambda x: x.replace("tajne", "[ukryte]"), log=lambda m: pytest.fail(m))
    t.pomiar = types.SimpleNamespace(zmierz=lambda _r: pomiar)
    s.z.obraz, s.z.zrodlo_prac = t, lambda k: (prace or {}).get(k, [])
    return t


def _runda(s, t):
    s.zegar[0] = T + t
    s.z.obraz.ktos_patrzy()
    s.z.runda()
    d = json.loads(s.z.obraz.plik.read_text(encoding="utf-8"))
    return d, {p["id"]: p for p in d["prace"]}


def test_obraz_pokazuje_prawdziwego_winnego_i_sumuje_sie_do_calosci(s):
    """24.12 14:49: render Jarva i trzy testy podagentów. Winny jest ten, kto bierze procesor, a nie ten, kto ma
    „render” w nazwie, i suma na ekranie to suma systemu."""
    s.sesja_omp()
    Zuz = OBR._obok("flota_zuzycie")
    z = lambda cpu, zdalne=(): Zuz.Zuzycie(cpu, 100 << 20, set(zdalne), [  # noqa: E731
        {"pid": 1, "polecenie": "render.py tajne", "cpu": cpu, "pamiec": 100 << 20}])
    pomiar = Zuz.Obraz(rdzenie=4, zajete=3.6, pamiec_razem=32 << 30, pamiec_zajeta=8 << 30, jarvo_czeka=0.3, prace={
        "sesja:x": z(0.6), "s:op/HarnessPi": z(1.4), "s:op/Goose": z(0.9, ["f2"]), "w:op/77": z(0.4), "silnik": z(0.0),
        "j:navidrome.service": z(0.02), "system": z(0.18), "sesja:jarvo_r_jarvo-web_nab12": z(0.1)})
    (s.jarvo / "konfig" / "flota-maszyny.json").write_text(json.dumps({"maszyny": [
        {"id": "f2", "nazwa": "flota-02", "ciezka": True}, {"id": "f3", "nazwa": "flota-03", "ciezka": True}]}), encoding="utf-8")
    s.wiadomosc("a", "[Strażnik CPU, nie właściciel] stój", 100, "pracuje", sesja_id="x")
    s.wiadomosc("b", "film z Mikołajem", 101, "wlaczony", 102, dopisany_do="a", sesja_id="y")
    _teraz(s, {"op": [
        {"nazwa": "HarnessPi", "stan": "pracuje", "od": T + 10, "opis": "egzamin", "model": "m"},
        {"nazwa": "Goose", "stan": "pracuje", "od": T + 10},
        {"id": "p:77:1:10", "nazwa": "budowa", "stan": "pracuje", "od": T + 10, "rodzic": "s:op/Goose"},
        {"nazwa": "Dawny", "stan": "gotowe", "od": T + 1, "koniec": T + 2}]}, pomiar)
    d, p = _runda(s, 200)
    serwer, f2, f3 = d["maszyny"]
    assert (serwer["kto"][0], serwer["stan"], f2["kto"], f3["kto"]) == ("s:op/HarnessPi", "przeciazona", ["s:op/Goose"], [])
    assert (p["sesja:x"]["opis"], p["sesja:x"]["wlasciciel"], p["sesja:x"]["klucze"]) == ("film z Mikołajem", True, ["sesja:y"])
    assert p["w:op/77"]["rodzaj"] == "praca" and p["s:op/HarnessPi"]["rodzic"] == "s:op"
    assert p["sesja:jarvo_r_jarvo-web_nab12"]["agent"] == "jarvo-web"
    assert not {"Dawny", "navidrome"} & {x["nazwa"] for x in d["prace"]}
    assert sum(x["cpu"] for x in d["prace"]) == pytest.approx(3.6, abs=0.05)
    assert "tajne" not in json.dumps(d) and p["sesja:x"]["procesy"][0]["polecenie"] == "render.py [ukryte]"
    assert d["zajete_od"] == {"f2": T + 200}
    assert _a("Dawny", T + 1) in s.os(201)                        # skończony podagent zostaje na osi dnia


def test_dopisek_w_innej_sesji_zachowuje_telefon_i_czas_rezerwacji(s):
    s.wiadomosc("a", "przygotuj szkic", 100, "pracuje", sesja_id="x")
    s.wiadomosc("b", "obejrzyj na telefonie", 101, "wlaczony", 102, dopisany_do="a", sesja_id="y")
    s.wiadomosc("c", "inna rozmowa", 103, "pracuje", sesja_id="z", watek="v")
    t = _teraz(s)
    t.m.zapisz(s.z.telefony, {"pixel": {"klucz": "sesja:y", "t": T + 199}})
    t.m.zapisz(s.state / t.m.PLIK_REZERWACJI, {"lista": [
        {"kto": "sesja:inna", "od": T + 198, "do": T + 600},
        {"kto": "sesja:y", "od": T + 199, "do": T + 1999}]})
    d, p = _runda(s, 200)
    assert p["sesja:x"]["do"] == T + 1999 and "telefon:pixel" in p["sesja:x"]["gdzie"]
    assert d["zajete_od"]["telefon:pixel"] == T + 200
    assert "do" not in p["sesja:z"] and "telefon:pixel" not in p["sesja:z"]["gdzie"]
    assert "do" not in _runda(s, 300)[1]["sesja:x"]


def test_pomiar_maszyny_nie_usuwa_zasobow_pracy_z_osi_dnia(s):
    s.sesja_omp()
    z = OBR._obok("flota_zuzycie")
    pomiar = z.Obraz(rdzenie=4, zajete=0.1, prace={"s:op/Build": z.Zuzycie(0.1, zdalne={"f2", "f3"})})
    praca = {"nazwa": "Build", "stan": "pracuje", "od": T, "zasoby": ["telefon:pixel", "f2", "model:astra"]}
    _teraz(s, {"op": [praca]}, pomiar)
    d, p = _runda(s, 110)
    assert set(p["s:op/Build"]["gdzie"]) == {"serwer", "f2", "f3", "telefon:pixel"}
    assert set(d["zajete_od"]) == {"f2", "f3", "telefon:pixel"}
    praca.update(stan="gotowe", koniec=T + 115, zasoby=[])
    _runda(s, 120)
    assert sorted(OS.wpis(s.z.plik, _a("Build", T))["zasoby"]) == ["f2", "f3", "model:astra", "telefon:pixel"]


def test_model_na_osi_jest_ten_sam_co_pod_rozmowa(s):
    """27.12: rozmowa Jarva szła na Astrze, pasek pod nią mówił „Astra”, a Oś „DS Flash” z ustawień profilu."""
    s.sesja_omp()
    _teraz(s)
    s.wiadomosc("a", "zrób", 100, "wysylanie")
    assert _runda(s, 110)[1]["p:a"]["model"] == "deepseek/deepseek-v4.1-flash"
    s.db.ustaw_model_czlonka("w", "jarvo", {"model": "gpt-6.3-astra", "provider": "openai-codex"})
    assert _runda(s, 120)[1]["p:a"]["model"] == "gpt-6.3-astra"           # przed wysłaniem liczy się wybór w rozmowie
    s.ustaw("a", stan="pracuje", wyslany_at=T + 121, sesja_id="S",
            payload=json.dumps({"prosba": "zrób", "model": {"model": "gpt-6.3-astra"}}))
    s.db.ustaw_model_czlonka("w", "jarvo", {"model": "gpt-6.2-astra", "provider": "openai-codex"})
    assert _runda(s, 130)[1]["sesja:S"]["model"] == "gpt-6.3-astra"       # tura idzie na modelu, z którym ją wysłano
    s.wiadomosc("o", "sprawdź serwer", 131, "pracuje", agent="s:op", watek="v")
    assert _runda(s, 140)[1]["s:op"]["model"] == "anthropic/claude-fable-5-2"
    (s.tmp / "op" / "skrzynka").mkdir(parents=True, exist_ok=True)
    (s.tmp / "op" / "skrzynka" / "model.json").write_text('{"model": "openai-codex/gpt-6.3-astra"}', encoding="utf-8")
    p = _runda(s, 150)[1]["s:op"]
    assert (p["model"], p["nazwa"], p["wlasciciel"]) == ("openai-codex/gpt-6.3-astra", "Operator", False)


def test_hermes_bez_sesji_nie_dostaje_pracy_operatora(s):
    s.sesja_omp()
    _teraz(s)
    s.wiadomosc("o", "sprawdź serwer", 100, "pracuje", agent="s:op")
    s.wiadomosc("h", "check prices", 101, "wysylanie", agent="op", watek="v")
    s.db.ustaw_model_czlonka("v", "op", {"model": "astra", "provider": "openai-codex"})
    p = _runda(s, 110)[1]
    assert set(p) == {"p:h", "s:op"}
    assert (p["s:op"]["nazwa"], p["s:op"]["opis"]) == ("Operator", "sprawdź serwer")
    assert tuple(p["p:h"][k] for k in ("nazwa", "opis", "model", "wlasciciel")) == ("op", "check prices", "astra", True)


def test_po_pracy_model_z_wlasnego_watku(s):
    s.watek("staly", "f:jarvo")
    s.watek("w_ab12")
    s.db.ustaw_sesje("w_ab12", "jarvo", "jarvo_w_ab12_jarvo")
    for watek, model in (("staly", "flash"), ("w_ab12", "astra")):
        s.db.ustaw_model_czlonka(watek, "jarvo", {"model": model, "provider": "openai-codex"})
    z = OBR._obok("flota_zuzycie")
    def dziala(pid):
        return z.Zuzycie(0.5, procesy=[{"pid": pid, "polecenie": "python", "cpu": 0.5, "pamiec": 0}])

    _teraz(s, pomiar=z.Obraz(rdzenie=4, zajete=1, prace={
        "sesja:jarvo_w_ab12_jarvo": dziala(21), "sesja:jarvo_r_jarvo": dziala(22)}))
    p = _runda(s, 110)[1]
    assert {(x["id"], x["stan"], x["model"]) for x in p.values() if x["rodzaj"] == "rozmowa"} == {
        ("sesja:jarvo_w_ab12_jarvo", "po_pracy", "astra"), ("sesja:jarvo_r_jarvo", "po_pracy", "flash")}


def test_koniec_procesu_zostawia_srednia_ale_nie_cudza_prace(s):
    s.sesja_omp()
    z = OBR._obok("flota_zuzycie")
    lista = [{"id": "p:77:1:10", "nazwa": "Raport", "stan": "pracuje", "od": T + 10}]
    pomiar = z.Obraz(rdzenie=4, zajete=1.5, prace={
        "w:op/77": z.Zuzycie(0.5, procesy=[{"pid": 78, "polecenie": "raport", "cpu": 0.5, "pamiec": 0}]),
        "s:op/Inspect": z.Zuzycie(0.4), "sesja:jarvo_r_jarvo-web": z.Zuzycie(0.3), "karta:t_4": z.Zuzycie(0.3)})
    _teraz(s, {"op": lista}, pomiar)
    assert _runda(s, 100)[1]["w:op/77"]["stan"] == "pracuje"
    lista.clear()
    d, prace = _runda(s, 110)
    p = prace["w:op/77"]
    assert (p["agent"], p["rodzaj"], p["stan"], p["rodzic"]) == ("op", "praca", "po_pracy", "s:op")
    assert d["maszyny"][0]["kto"] == ["w:op/77"] and prace["zakonczone"]["cpu"] == 1
    pomiar.prace["w:op/77"].procesy.clear()
    d, prace = _runda(s, 120)
    assert not d["maszyny"][0]["kto"] and all("agent" not in p for p in prace.values())
    assert prace["zakonczone"]["rodzaj"] == "tlo" and sum(p["cpu"] for p in prace.values()) == 1.5


def test_czas_budowy_odswieza_sie_po_udanych_biegach(s):
    s.sesja_omp()
    lista = []
    _teraz(s, {"op": lista})
    for i, czas in enumerate((10, 20, 50, 60, 70)):
        od = 100 * (i + 1)
        p = {"id": f"p:7:1:{od}", "nazwa": "budowa", "od": T + od, "stan": "pracuje"}
        lista[:] = [p]
        praca = _runda(s, od)[1]["w:op/7"]
        assert praca.get("do") == (None if i < 2 else T + od + (20 if i < 4 else 50))
        p.update(stan="gotowe", koniec=T + od + czas)
        _runda(s, od + czas)


def test_krotkie_prace_zostawiaja_model_na_osi(s):
    s.sesja_omp()
    _teraz(s, {"op": [{"nazwa": "Test", "stan": "gotowe", "od": T, "koniec": T + 2, "model": "opus"},
                      {"id": "p:8:1:1", "nazwa": "Build", "stan": "blad", "od": T, "koniec": T + 3, "model": "astra"}]})
    assert not _runda(s, 110)[1]
    assert [(w["stan"], json.loads(w["zasoby"])) for w in s.os(111).values()] == [
        ("gotowe", ["model:opus"]), ("blad", ["model:astra"])]


def test_osobne_listy_operatora_i_kernela_oraz_usuniecie_ostatniej_sesji(s):
    s.sesja_omp()
    plik = s.jarvo / "konfig" / "sesje.json"
    konf = json.loads(plik.read_text(encoding="utf-8"))
    konf["kernel"] = {"nazwa": "Kernel", "skrzynka": str(s.tmp / "kernel" / "skrzynka"),
                      "panel": {"zaplecze": "omp", "sesje": str(s.tmp / "kernel" / "sesje"), "sesja": "abcdef123456"}}
    plik.write_text(json.dumps(konf), encoding="utf-8")
    agent = {"nazwa": "Explore", "stan": "pracuje", "od": T, "model": "opus"}
    listy = {"op": [{**agent, "opis": "system"}], "kernel": [{**agent, "opis": "build"}]}
    t = _teraz(s, listy)
    p = _runda(s, 110)[1]
    assert (p["s:op/Explore"]["opis"], p["s:kernel/Explore"]["opis"]) == ("system", "build")
    listy["op"] = None
    listy["kernel"] = [{**agent, "opis": "deploy"}]
    _runda(s, 120)
    op, kernel = _a("Explore", T), _a("Explore", T, "kernel")
    assert s.os(121)[kernel]["tytul"] == "Explore: deploy"
    assert s.stany(122)[op] == ("w_toku", None)
    logi = []
    t.log = logi.append
    listy["op"] = [{**agent, "od": "?"}]
    listy["kernel"] = [{**agent, "opis": "release"}]
    assert _runda(s, 125)[1]["s:kernel/Explore"]["opis"] == "release"
    assert logi and s.stany(126)[op] == ("w_toku", None)
    assert s.os(127)[kernel]["tytul"] == "Explore: release"
    plik.write_text("{", encoding="utf-8")
    _runda(s, 130)
    assert s.stany(131)[op] == s.stany(132)[kernel] == ("w_toku", None)
    plik.write_text("{}", encoding="utf-8")
    assert not _runda(s, 140)[1]
    assert s.stany(141)[op] == s.stany(142)[kernel] == ("przerwane", 140)


def test_rownolegle_biegi_nie_przypisuja_wspolnego_pomiaru_pierwszemu(s):
    s.sesja_omp()
    z = OBR._obok("flota_zuzycie")
    lista = [{"nazwa": "Explore", "stan": "pracuje", "od": T + i, "opis": opis} for i, opis in enumerate(("kod", "testy"))]
    _teraz(s, {"op": lista}, z.Obraz(rdzenie=4, zajete=1, prace={"s:op/Explore": z.Zuzycie(1)}))
    d, p = _runda(s, 110)
    assert len(d["prace"]) == len(p)
    assert {(x["opis"], x["cpu"]) for x in p.values() if x.get("stan") == "pracuje"} == {("kod", 0), ("testy", 0)}
    assert p["s:op/Explore"]["cpu"] == sum(x["cpu"] for x in p.values()) == 1
    assert d["maszyny"][0]["kto"] == ["s:op/Explore"]
    lista.reverse()
    assert _runda(s, 120)[1] == p


def test_maszyna_jest_zajeta_od_pierwszego_polecenia_a_nie_od_startu_agenta(s):
    t = _teraz(s)
    praca, nic = [{"gdzie": ["serwer", "flota-02"], "od": 10.0}], [{"gdzie": ["serwer"]}]
    assert t.zajete_od(praca, 1000.0) == {"flota-02": 1000.0}
    assert t.zajete_od(nic, 1060.0) == {}                               # przerwa między poleceniami
    assert t.zajete_od(praca, 1100.0) == {"flota-02": 1000.0}
    t.m.zapisz(t.plik, {"at": 1100.0, "zajete_od": {"flota-02": 1000.0, "zla": "x"}})
    t = _teraz(s)                                                      # nowy start panelu bierze początek z obrazu
    assert t.zajete_od(praca, 1110.0) == {"flota-02": 1000.0}
    assert t.zajete_od(nic, 1300.0) == {} and t.zajete_od(praca, 1301.0) == {"flota-02": 1301.0}


def test_blad_obrazu_nie_zatrzymuje_osi(s):
    logi = []
    s.sesja_omp()
    t = _teraz(s, {"op": [{"nazwa": "Build", "stan": "pracuje", "od": T, "model": "opus"}]})
    t.log = logi.append
    t.pomiar = types.SimpleNamespace(zmierz=lambda _r: 1 / 0)
    s.wiadomosc("a", "zrób", 100, "pracuje", sesja_id="S")
    d, p = _runda(s, 110)
    assert p["sesja:S"]["stan"] == "pracuje" and d["maszyny"] == [] and "ZeroDivisionError" in logi[0]
    assert p["s:op/Build"]["model"] == "opus"
    assert OS.wpis(s.z.plik, _a("Build", T))["zasoby"] == ["model:opus"]
    assert "Serwer zajęty" not in TERAZ.blok(s.z.plik, s.z.telefony, "jarvo", set(), T + 111)


def test_blad_konfiguracji_maszyn_nie_blokuje_osi(s, monkeypatch):
    s.sesja_omp()
    t = _teraz(s, {"op": [{"nazwa": "Build", "stan": "pracuje", "od": T}]})
    logi = []
    t.log = logi.append

    def blad(_katalog):
        raise ValueError("limit")

    monkeypatch.setattr(t.m.Konfiguracja, "wczytaj", blad)
    s.wiadomosc("a", "build", 100, "pracuje")
    t.runda(s.z, T + 110)
    assert OS.wpis(s.z.plik, "p:a")["stan"] == OS.wpis(s.z.plik, _a("Build", T))["stan"] == "w_toku"
    assert "ValueError" in logi[0]


def test_nazwa_uslugi_z_opisu_jednostki():
    assert OBR.opis_uslugi("Kopia Jarva i operacji (bez sekretów)", "kopia.service") == "Kopia Jarva i operacji"
    for bez in ("", "kopia.service", "/usr/bin/bash -c praca", "[systemd-run] /usr/bin/x"):
        assert OBR.opis_uslugi(bez, "kopia.service") == ""
    for sesja, agent in (("jarvo_r_jarvo", "jarvo"), ("jarvo_r_jarvo-web-lekki-v1", "jarvo-web"), ("inna", "jarvo"),
                         ("jarvo_w_001a2c211db956fce58eb_jarvo-ads", "jarvo-ads"), ("jarvo_w_00ab_nadzor", "jarvo")):
        assert OBR.agent_sesji(sesja) == agent, sesja


def test_opis_widocznej_uslugi_jest_utajniony_i_zapamietany(s, monkeypatch):
    z = OBR._obok("flota_zuzycie")
    pomiar = z.Obraz(rdzenie=4, zajete=1, prace={
        "j:kopia.service": z.Zuzycie(1, procesy=[{"polecenie": "kopia", "cpu": 1, "pamiec": 0}])})
    t, pytania = _teraz(s, pomiar=pomiar), []

    def run(argv, **_kw):
        pytania.append(argv[-1])
        if len(pytania) == 1:
            raise subprocess.TimeoutExpired(argv, 5)
        return types.SimpleNamespace(returncode=1 if len(pytania) == 2 else 0,
                                     stdout="Kopia Jarva tajne (nocna)\n" if argv[-1] == "kopia.service" else "\n")
    monkeypatch.setattr(OBR.subprocess, "run", run)
    wpisy = {"op": types.SimpleNamespace(nazwa="Operator")}
    for i, oczekiwana in enumerate(("kopia", "kopia", "Kopia Jarva [ukryte]", "Kopia Jarva [ukryte]")):
        d, p = _runda(s, 100 + i * OS.RUNDA_S)
        assert p["j:kopia.service"]["nazwa"] == oczekiwana
        assert "tajne" not in json.dumps(d)
    assert [t._nazwa_uslugi(j, wpisy) for j in ("radio.service", "jarvo-sesja@op.service")] == ["radio", "Operator"]
    assert pytania == ["kopia.service"] * 3 + ["radio.service"]


@pytest.mark.linux_only
def test_zgloszona_praca_zna_podagenta_ktory_ja_puscil(s, tmp_path):
    t = _teraz(s)
    sk = tmp_path / "skrzynka"
    (sk / "w-tle").mkdir(parents=True)
    proc = subprocess.Popen([sys.executable, "-c", "print(1, flush=True); input()"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            env={**os.environ, "PI_SESSION_FILE": "/d/s/1_a/Render.jsonl"})
    try:
        proc.stdout.readline()
        (sk / "w-tle" / "1.json").write_text(json.dumps({"praca": 77, "pid": proc.pid, "jednostka": "budowa.scope"}), encoding="utf-8")
        (sk / "w-tle" / "2.json").write_text("[zepsuty", encoding="utf-8")
        w = types.SimpleNamespace(skrzynka=sk)
        assert t._zgloszenie(w, 77, {"op": "/d/s"}) == ("budowa.scope", "s:op/Render")
        assert t._zgloszenie(w, 78, {"op": "/d/s"}) == ("", "")
    finally:
        proc.communicate(b"\n")


@pytest.mark.parametrize("zajete,mierzy", [(3.6, True), (0.2, False)])
def test_zajety_serwer_mierzy_maszyny_takze_bez_otwartej_osi(s, zajete, mierzy):
    (s.jarvo / "konfig").mkdir(parents=True)
    (s.jarvo / "konfig" / "flota-maszyny.json").write_text(json.dumps({"maszyny": [{"id": "f3", "ciezka": True}], "pomiar": [
        sys.executable, "-c", 'print(\'{"f3": {"stan": "suspended"}}\')']}), encoding="utf-8")
    Zuz = OBR._obok("flota_zuzycie")
    t = _teraz(s, None, Zuz.Obraz(rdzenie=4, zajete=zajete, pamiec_razem=1, pamiec_zajeta=1, jarvo_czeka=0.0, prace={}))
    s.zegar[0] = T + 100
    s.z.runda()
    assert t._zdalne.acquire(timeout=20)                                # koniec pomiaru w tle
    assert (s.state / "flota-zdalne.json").exists() is mierzy
    if mierzy:
        d, _ = _runda(s, 110)
        assert (d["maszyny"][1]["stan"], d["maszyny"][1]["pomiar_at"]) == ("spi", T + 100)


def test_praca_zdalna_odswieza_stary_pomiar_bez_otwartej_osi(s):
    s.sesja_omp()
    (s.jarvo / "konfig" / "flota-maszyny.json").write_text(json.dumps({
        "maszyny": [{"id": "f3", "rdzenie": 4}], "pomiar": [
            sys.executable, "-c", """print('{"f3":{"stan":"running","cpu":96}}')"""]}))
    z = OBR._obok("flota_zuzycie")
    pomiar = z.Obraz(rdzenie=4, zajete=0.1, prace={"s:op/Build": z.Zuzycie(0.1, zdalne={"f3"})})
    t = _teraz(s, {"op": [{"nazwa": "Build", "stan": "pracuje", "od": T + 95}]}, pomiar)
    t.m.zapisz(s.state / t.m.PLIK_ZDALNYCH, {"at": T, "maszyny": {"f3": {"stan": "running", "cpu": 2, "widziana": T}}})
    s.zegar[0] = T + 100
    s.z.runda()
    assert t._zdalne.acquire(timeout=10)
    try:
        d, _ = _runda(s, 110)
        assert d["maszyny"][1]["stan"] == "pelna" and d["maszyny"][1]["zajete"] == 3.84
    finally:
        t._zdalne.release()


def test_zdalny_plan_nie_jest_wolna_maszyna_przed_tura(s):
    (s.jarvo / "konfig").mkdir(parents=True)
    (s.jarvo / "konfig" / "flota-maszyny.json").write_text(json.dumps({"maszyny": [
        {"id": "a", "nazwa": "Box A", "ciezka": True, "rdzenie": 4},
        {"id": "b", "nazwa": "Box B", "ciezka": True, "rdzenie": 4}]}), encoding="utf-8")
    z = OBR._obok("flota_zuzycie")
    t = _teraz(s, pomiar=z.Obraz(rdzenie=4, zajete=4, prace={}))
    t.m.zapisz(s.state / t.m.PLIK_ZDALNYCH, {"at": T, "maszyny": {"a": {"stan": "running", "cpu": 1, "widziana": T}}})
    _runda(s, 100)
    konf = t.m.Konfiguracja.wczytaj(s.jarvo / "konfig")
    assert t.m.zapytaj(s.state, konf, t.m.Prosba(rdzenie=4), zegar=t.zegar).wynik == "idz"
    _runda(s, 170)
    for en in (True, False):
        blok = TERAZ.maszyna(t.plik, set(), T + 171, en)
        assert "jarvo flota miejsce" in blok and "Box" not in blok
    _runda(s, 200)
    assert "Wolne maszyny: Box A." in TERAZ.maszyna(t.plik, set(), T + 201)
    assert "Free machines: Box A." in TERAZ.maszyna(t.plik, set(), T + 201, True)
    _runda(s, 295)
    assert "Box" not in TERAZ.maszyna(t.plik, set(), T + 300)


def test_trasa_teraz(s):
    fastapi = pytest.importorskip("fastapi")
    from fastapi.testclient import TestClient
    t = _teraz(s)
    router = fastapi.APIRouter()
    OBR.dolacz(router, obraz=t)
    app = fastapi.FastAPI()
    app.include_router(router)
    k = TestClient(app)
    s.zegar[0] = T
    assert k.get("/flota/teraz").json() == {"at": None, "maszyny": [], "prace": [], "teraz": T}
    s.wiadomosc("a", "zrób", 100, "pracuje", sesja_id="S")
    _runda(s, 110)
    s.zegar[0] = T + 140
    d = k.get("/flota/teraz").json()
    assert (d["at"], d["teraz"], d["prace"][0]["id"]) == (T + 110, T + 140, "sesja:S")
    assert k.get("/flota/teraz", headers={"Sec-Fetch-Site": "cross-site"}).status_code == 403


# ------------------------------------------------------------------------------------------------ blok przed turą

@pytest.mark.linux_only
def test_od_licznikow_do_bloku_przed_tura(s, monkeypatch):
    from test_flota_zuzycie import System

    s.sesja_omp()
    sys_ = System(s.tmp, monkeypatch)
    grupa = sys_.uzytkownik / "jarvo-sesja@op.service"
    env = {"PI_SESSION_FILE": str(s.tmp / "op" / "sesje" / "1_01a13b13-14db" / "Build.jsonl")}
    sys_.grupa(grupa, pidy=(10, 11))
    sys_.proces(10, 1, env=env)
    sys_.proces(11, 10, argi=("ssh", "flota-02", "make"))
    (s.jarvo / "konfig" / "flota-maszyny.json").write_text(
        json.dumps({"maszyny": [{"id": "f2", "nazwa": "flota-02", "ciezka": True, "wzory": ["flota-02"]},
                                {"id": "f3", "nazwa": "flota-03", "ciezka": True}]}), encoding="utf-8")
    t = _teraz(s, {"op": [{"nazwa": "Build", "stan": "pracuje", "od": T, "model": "opus"}]})
    t.pomiar = t.z.Pomiar.nowy(cgroup=sys_.cg, proc=sys_.proc)
    t.m.zapisz(s.state / t.m.PLIK_ZDALNYCH, {"at": T, "maszyny": {
        "f3": {"stan": "running", "cpu": 5, "rdzenie": 4, "widziana": T}}})
    _runda(s, 100)
    assert OS.wpis(s.z.plik, _a("Build", T))["zasoby"] == ["model:opus"]
    sys_.czas += 10
    sys_.zegar(zajete=32, wolne=8)
    sys_.grupa(sys_.cg, 32)
    sys_.grupa(sys_.uzytkownik, 32)
    sys_.grupa(grupa, 32, (10, 11))
    sys_.proces(11, 10, czas=32, argi=("ssh", "flota-02", "make"))
    d, p = _runda(s, 110)
    assert d["maszyny"][0]["kto"] == ["s:op/Build"]
    assert p["s:op/Build"]["cpu"] == 3.2
    assert OS.wpis(s.z.plik, _a("Build", T))["zasoby"] == ["model:opus", "f2"]
    assert "Serwer zajęty w 80%: Build 80%. Wolne maszyny: flota-03." in TERAZ.blok(
        s.z.plik, s.z.telefony, "jarvo", set(), T + 111)
    user = s.jarvo / "knowledge" / "user"
    user.mkdir(parents=True)
    (user / "USER.md").write_text("- Język: angielski: pisz po angielsku\n", encoding="utf-8")
    assert "The server is 80% busy: Build 80%. Free machines: flota-03." in TERAZ.blok(
        s.z.plik, s.z.telefony, "jarvo", set(), T + 112)
    # Koniec między pomiarami nie może usunąć maszyny ani pierwszego modelu z historii pracy.
    s.z.zrodlo_prac = lambda _: [{"nazwa": "Build", "stan": "gotowe", "od": T, "koniec": T + 113, "model": "astra"}]
    _runda(s, 120)
    w = OS.wpis(s.z.plik, _a("Build", T))
    assert (w["stan"], w["zasoby"]) == ("gotowe", ["model:opus", "f2", "model:astra"])


def test_blok_mowi_kto_zajmuje_serwer_i_gdzie_isc(tmp_path):
    baza = tmp_path / "jarvo" / "state" / "os-floty.db"
    baza.parent.mkdir(parents=True)

    def blok(stan, wiek=10, wlasne=("sesja:moja",)):
        baza.with_name("flota-teraz.json").write_text(json.dumps({"at": T, "maszyny": [
            {"id": "serwer", "rdzenie": 4, "zajete": 3.0, "zabrane": 0.2, "stan": stan},
            {"id": "f1", "nazwa": "flota-01", "ciezka": True, "stan": "zajeta", "kto": []},
            {"id": "f3", "nazwa": "flota-03", "ciezka": True, "rdzenie": 4, "stan": "spi", "pomiar_at": T, "kto": []},
            {"id": "brak", "ciezka": True, "rdzenie": 4},
            {"id": "stara", "ciezka": True, "rdzenie": 4, "stan": "spi", "pomiar_at": T - 299},
            {"id": "przyszla", "ciezka": True, "rdzenie": 4, "stan": "wolna", "pomiar_at": T + 60, "zajete": 0},
            {"id": "bez_cpu", "ciezka": True, "rdzenie": 4, "stan": "wolna", "pomiar_at": T},
            {"id": "f4", "nazwa": "flota-04", "ciezka": True, "stan": "nieznana", "kto": []}], "prace": [
            {"id": "s:op/Testy", "nazwa": "Testy", "rodzaj": "podagent", "cpu": 1.6},
            {"id": "sesja:x", "klucze": ["sesja:moja"], "nazwa": "Jarvo", "rodzaj": "rozmowa", "cpu": 0.8},
            {"id": "silnik", "nazwa": "silnik", "rodzaj": "tlo", "cpu": 0.4}]}), encoding="utf-8")
        return TERAZ.blok(baza, tmp_path / "brak.json", "jarvo", set(wlasne), T + wiek)
    assert blok("przeciazona").startswith(
        "Serwer zajęty w 80%: Testy 40%. Wolne maszyny: flota-03.\nBudowę, testy i render zaczynaj przez `jarvo flota miejsce")
    assert blok("pelna", wiek=100) == "" == blok("wolna")
    user = tmp_path / "jarvo" / "knowledge" / "user"
    user.mkdir(parents=True)
    (user / "USER.md").write_text("- Język: angielski: pisz do mnie i oddawaj wyniki po angielsku\n", encoding="utf-8")
    assert blok("pelna").startswith("The server is 80% busy: Testy 40%. Free machines: flota-03.\nStart builds")
    baza.with_name("flota-teraz.json").write_text("[1", encoding="utf-8")
    assert TERAZ.blok(baza, tmp_path / "brak.json", "jarvo", set(), T) == ""
