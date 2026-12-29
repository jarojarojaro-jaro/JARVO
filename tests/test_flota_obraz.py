"""Oś floty: praca w toku, kolejka i obraz „teraz” (hq/plugin/os_floty.py, hq/plugin/flota_obraz.py) na prawdziwych bazach
panelu w tmp: ostatnie zlecenie właściciela, meldunki programów, podagenci i prace w tle, model jak pod rozmową, kto
i od kiedy zajmuje maszyny, trasa GET /flota/teraz i blok przed turą."""
from __future__ import annotations

import json
import sqlite3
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
    assert s.stany(901) == {"p:a": ("gotowe", 200.0), "p:b": ("gotowe", 901.0), "p:q": ("w_toku", None),
                            "p:m": ("gotowe", 261.0)}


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


def test_podagent_i_praca_w_tle_maja_wpis_od_startu_do_konca(s):
    def prace(stan, **kw):
        return {"op": [{"nazwa": "Render", "opis": "film", "stan": stan, "od": T + 100, "koniec": T + 180,
                        "zasoby": ["flota-02", "model:opus"], **kw},
                       {"id": "p:7:1:120", "nazwa": "budowa", "stan": "pracuje", "od": T + 120}]}
    s.z.prace = prace("pracuje", kroki=1)
    s.os(130)
    zmieniono = s.os(131)["a:op:Render:%d" % (T + 100)]["zmieniono_at"]
    s.z.prace = prace("pracuje", kroki=9)
    assert s.os(140)["a:op:Render:%d" % (T + 100)]["zmieniono_at"] == zmieniono      # sam licznik kroków to nie zmiana
    s.z.prace = prace("gotowe", wynik="Film gotowy")
    w = s.os(190)
    r, b = w["a:op:Render:%d" % (T + 100)], w["b:op:p:7:1:120"]
    assert (r["tytul"], r["stan"], r["koniec_at"], r["wynik"], json.loads(r["zasoby"])) == (
        "Render: film", "gotowe", T + 180, "Film gotowy", ["flota-02", "model:opus"])
    assert b["stan"] == "w_toku" and OS.ID_RE.match(r["id"]) and OS.ID_RE.match(b["id"])
    assert s.os(195)["b:op:p:7:1:120"]["stan"] == "w_toku"              # runda bez listy niczego nie zamyka
    s.z.prace = {"inna": []}
    assert s.os(197)["b:op:p:7:1:120"]["stan"] == "w_toku"              # ani lista innej sesji
    s.z.prace = {"op": []}
    b = s.os(200)["b:op:p:7:1:120"]
    assert b["stan"] == "gotowe" and "wyniku nie znam" in b["wynik"]     # koniec bez wyniku nie udaje powodzenia
    s.z.prace = {"op": [{"nazwa": "Audyt", "stan": "pracuje", "od": T + 300, "zasoby": ["model:opus"]}]}
    s.os(310)
    s.z.prace = {"op": []}
    assert s.os(320)["a:op:Audyt:%d" % (T + 300)]["stan"] == "przerwane"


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
    assert "a:op:Dawny:%d" % (T + 1) in s.os(201)                        # skończony podagent zostaje na osi dnia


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
    t = _teraz(s)
    t.log = logi.append
    t.pomiar = types.SimpleNamespace(zmierz=lambda _r: 1 / 0)
    s.wiadomosc("a", "zrób", 100, "pracuje", sesja_id="S")
    d, p = _runda(s, 110)
    assert p["sesja:S"]["stan"] == "pracuje" and d["maszyny"] == [] and "ZeroDivisionError" in logi[0]


def test_nazwa_uslugi_z_opisu_jednostki():
    assert OBR.opis_uslugi("Kopia Jarva i operacji (bez sekretów)", "kopia.service") == "Kopia Jarva i operacji"
    for bez in ("", "kopia.service", "/usr/bin/bash -c praca", "[systemd-run] /usr/bin/x"):
        assert OBR.opis_uslugi(bez, "kopia.service") == ""
    for sesja, agent in (("jarvo_r_jarvo", "jarvo"), ("jarvo_r_jarvo-web-lekki-v1", "jarvo-web"), ("inna", "jarvo"),
                         ("jarvo_w_001a2c211db956fce58eb_jarvo-ads", "jarvo-ads"), ("jarvo_w_00ab_nadzor", "jarvo")):
        assert OBR.agent_sesji(sesja) == agent, sesja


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

def test_blok_mowi_kto_zajmuje_serwer_i_gdzie_isc(tmp_path):
    baza = tmp_path / "jarvo" / "state" / "os-floty.db"
    baza.parent.mkdir(parents=True)

    def blok(stan, wiek=10, wlasne=("sesja:moja",)):
        baza.with_name("flota-teraz.json").write_text(json.dumps({"at": T, "maszyny": [
            {"id": "serwer", "rdzenie": 4, "zajete": 3.0, "zabrane": 0.2, "stan": stan},
            {"id": "f1", "nazwa": "flota-01", "ciezka": True, "stan": "zajeta", "kto": []},
            {"id": "f3", "nazwa": "flota-03", "ciezka": True, "stan": "spi", "kto": []}], "prace": [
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
