"""Kanał Aktualizacje (hq/plugin/raporty.py, docs/HQ.md „Aktualizacje”): raport z zapisu przebiegu crona Hermesa
(odpowiedź, wyjście skryptu, błąd; cisza pominięta), trwałe archiwum ponad retencję Hermesa, filtr po rodzaju, strony,
znacznik przeczytanych, Przegląd dnia (karty per agent, kolejność, rutyny wewnętrzne w „Stan systemu”, oznaczenia
gotowe / pominięte i licznik kart), trasy GET /raporty, /raporty/przeglad, POST /raporty/przeczytane i
/raporty/przeglad, zdarzenia strumienia."""
from __future__ import annotations

import json
import os

import pytest
from conftest import load_script

R = load_script("hq/plugin/raporty.py", "jarvo_test_raporty")

NAGLOWEK = "# Cron Job: {nazwa}\n\n**Job ID:** {id}\n**Run Time:** 2026-11-18 07:50:58\n**Schedule:** 50 7 * * *\n\n"


def _agent(nazwa, jid, odpowiedz, prompt="## Prompt\n\nSkill z sekcją ## Response w treści\n\n"):
    return NAGLOWEK.format(nazwa=nazwa, id=jid) + prompt + f"## Response\n\n{odpowiedz}\n"


def _skrypt(nazwa, jid, reszta):
    return (f"# Cron Job: {nazwa}\n\n**Job ID:** {jid}\n**Run Time:** 2026-11-18 07:15:49\n"
            f"**Mode:** no_agent (script)\n{reszta}")


def _zapisz(dane, zadanie, stem, tresc, ts, profil="jarvo"):
    p = dane / "profiles" / profil / "cron" / "output" / zadanie / f"{stem}.md"
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text(tresc, encoding="utf-8")
    os.utime(p, (ts, ts))
    os.utime(p.parent, (ts, ts))
    return p


def test_raport_z_zapisu_przebiegu():
    r = R.raport(_agent("Poranny brief", "jarvo-daily-brief", "☀️ Brief B-2026-11-18 · Dzień dobry.\n1. decyzja"))
    assert r == {"nazwa": "Poranny brief", "tekst": "☀️ Brief B-2026-11-18 · Dzień dobry.\n1. decyzja", "blad": False}
    for cichy in ("[SILENT]", "`[SILENT]`", "Nic nowego.\n[SILENT]", "[SILENT]\nnic", "SILENT", "NO_REPLY", "no reply."):
        assert R.raport(_agent("Patrol floty", "jarvo-patrol", cichy)) is None, cichy
    assert R.raport(_agent("Patrol floty", "jarvo-patrol", "Uwaga: [SILENT] w środku zdania to treść"))["tekst"]
    assert R.raport(_skrypt("Nowe wersje", "jarvo-new-versions", "\n---\n\nHermes v0.13 → v0.14\n")) == {
        "nazwa": "Nowe wersje", "tekst": "Hermes v0.13 → v0.14", "blad": False}
    assert R.raport(_skrypt("Nowe wersje", "jarvo-new-versions", "**Status:** silent (empty output)\n")) is None
    assert R.raport(_skrypt("Nowe wersje", "x", "**Status:** silent (wakeAgent=false)\n")) is None
    blad = R.raport(_skrypt("Świeżość wiedzy", "x", "**Status:** script failed\n\nTraceback: KeyError\n"))
    assert blad == {"nazwa": "Świeżość wiedzy", "tekst": "Traceback: KeyError", "blad": True}
    brama = NAGLOWEK.format(nazwa="Patrol floty", id="jarvo-patrol") + "Script gate returned `wakeAgent=false` — agent skipped.\n"
    assert R.raport(brama) is None
    awaria = NAGLOWEK.format(nazwa="Patrol floty", id="jarvo-patrol") + "## Error\n\n```\nRuntimeError: model\n```\n"
    assert R.raport(awaria) == {"nazwa": "Patrol floty", "tekst": "RuntimeError: model", "blad": True}


@pytest.fixture
def arch(tmp_path):
    dane = tmp_path / "dane"
    zegar = [1000.0]
    a = R.Archiwum(dane, tmp_path / "jarvo" / "state" / "raporty.db",
                   utajnij=lambda t: t.replace("sk-tajny", "[ukryte]"), zegar=lambda: zegar[0])
    return a, dane, zegar


def test_archiwum_zbiera_raz_i_trzyma_ponad_retencje(arch):
    a, dane, _ = arch
    assert a.lista() == {"raporty": [], "rodzaje": [], "nieprzeczytane": 0, "przeczytane_do": 0.0, "dalej": None}
    assert not a.plik.exists()                       # odczyt nie zakłada archiwum
    _zapisz(dane, "jarvo-daily-brief", "2026-11-17_07-50-56", _agent("Poranny brief", "jarvo-daily-brief", "Brief 17"), 1_000)
    _zapisz(dane, "jarvo-daily-brief", "2026-11-18_07-50-58", _agent("Poranny brief", "jarvo-daily-brief", "Brief 18 sk-tajny"), 3_000)
    _zapisz(dane, "jarvo-patrol", "2026-11-18_07-01-00", _agent("Patrol floty", "jarvo-patrol", "[SILENT]"), 2_000)
    p = _zapisz(dane, "jarvo-patrol", "2026-11-18_07-32-54", _agent("Patrol floty", "jarvo-patrol", "✅ Misja zamknięta"), 2_500)
    nowe = a.zbierz()
    assert [(n["rodzaj"], n["tekst"]) for n in sorted(nowe, key=lambda n: n["ts"])] == [
        ("jarvo-daily-brief", "Brief 17"), ("jarvo-patrol", "✅ Misja zamknięta"), ("jarvo-daily-brief", "Brief 18 [ukryte]")]
    assert nowe[0]["id"].startswith("jarvo/jarvo-") and a.zbierz() == []
    p.unlink()                                       # Hermes przyciął stare zapisy (cron.output_retention)
    os.utime(p.parent, (2_600, 2_600))
    assert a.zbierz() == []
    lista = a.lista()
    assert [r["tekst"] for r in lista["raporty"]] == ["Brief 18 [ukryte]", "✅ Misja zamknięta", "Brief 17"]
    assert all(r["nowy"] and r["profil"] == "jarvo" and r["blad"] is False for r in lista["raporty"])
    assert lista["rodzaje"] == [{"rodzaj": "jarvo-daily-brief", "nazwa": "PORANNY BRIEF", "liczba": 2, "ostatni": 3000.0},
                                {"rodzaj": "jarvo", "nazwa": "JARVO", "liczba": 1, "ostatni": 2500.0}]
    assert [r["nazwa"] for r in lista["raporty"]] == ["PORANNY BRIEF", "JARVO", "PORANNY BRIEF"]
    assert lista["nieprzeczytane"] == 1                  # dzisiejsza karta Jarva (dwa briefy); patrol bez uwag nie jest kartą


def test_filtr_strony_i_przeczytane(arch):
    a, dane, _ = arch
    for i in range(5):
        _zapisz(dane, "jarvo-patrol", f"p{i}", _agent("Patrol floty", "jarvo-patrol", f"patrol {i}"), 100 + i)
    _zapisz(dane, "jarvo-weekly-review", "w0", _agent("Przegląd tygodnia", "jarvo-weekly-review", "tydzień"), 200)
    _zapisz(dane, "jarvo-new-versions", "n0", _skrypt("Nowe wersje", "jarvo-new-versions", "\n---\n\nnowa wersja\n"), 150,
            profil="jarvo-kernel")
    a.zbierz()
    s1 = a.lista(rodzaj="jarvo-patrol", limit=2)
    assert [r["tekst"] for r in s1["raporty"]] == ["patrol 4", "patrol 3"] and s1["dalej"] == 103.0
    s2 = a.lista(rodzaj="jarvo-patrol", przed=s1["dalej"], limit=2)
    assert [r["tekst"] for r in s2["raporty"]] == ["patrol 2", "patrol 1"]
    assert a.lista(rodzaj="jarvo-patrol", przed=101.0, limit=2)["dalej"] is None
    assert a.lista()["raporty"][1]["profil"] == "jarvo-kernel"
    # licznik = karty dnia do przejrzenia (karta Jarva z przeglądem tygodnia), znacznik przeczytanych go nie zmienia
    assert a.przeczytane(150.0) == {"nieprzeczytane": 1, "przeczytane_do": 150.0}
    assert a.przeczytane(10.0)["przeczytane_do"] == 150.0           # stara karta nie cofa znacznika
    assert a.przeczytane(9e9)["przeczytane_do"] == 200.0            # nie dalej niż najnowszy raport
    assert a.licznik() == {"nieprzeczytane": 1, "przeczytane_do": 200.0}
    assert [r["nowy"] for r in a.lista()["raporty"]] == [False] * 7


def test_dzien_sasiedzi_i_kalendarz(arch):
    """Widok dnia: okno [od, przed) z czasem najbliższego raportu przed i po (‹ › skaczą po dniach z raportami, też
    w obrębie filtra rodzaju); kalendarz: wpisy bez treści z „nowy” i błędem."""
    a, dane, _ = arch
    _zapisz(dane, "jarvo-daily-brief", "b1", _agent("Poranny brief", "jarvo-daily-brief", "Brief 1"), 1_000)
    _zapisz(dane, "jarvo-patrol", "p1", _agent("Patrol floty", "jarvo-patrol", "Patrol 1"), 5_000)
    _zapisz(dane, "jarvo-daily-brief", "b2", _agent("Poranny brief", "jarvo-daily-brief", "Brief 2"), 9_000)
    _zapisz(dane, "jarvo-patrol", "p2", _skrypt("Patrol floty", "jarvo-patrol", "**Status:** script failed\n\nKeyError\n"), 9_500)
    a.zbierz()
    dzien = a.lista(od=4_000, przed=6_000)
    assert [r["tekst"] for r in dzien["raporty"]] == ["Patrol 1"]
    assert (dzien["poprzedni"], dzien["nastepny"]) == (1_000.0, 9_000.0)
    tylko_briefy = a.lista(od=4_000, przed=6_000, rodzaj="jarvo-daily-brief")
    assert tylko_briefy["raporty"] == [] and (tylko_briefy["poprzedni"], tylko_briefy["nastepny"]) == (1_000.0, 9_000.0)
    skraj = a.lista(od=9_000, przed=10_000, rodzaj="jarvo-patrol")
    assert (skraj["poprzedni"], skraj["nastepny"]) == (5_000.0, None)
    assert "poprzedni" not in a.lista()                              # bez okna dnia: bez sąsiadów
    a.przeczytane(5_000)
    k = a.kalendarz(0, 9_500)                                        # koniec okna wyłączny
    assert k["wpisy"] == [{"ts": 1_000.0, "rodzaj": "jarvo-daily-brief", "nowy": False, "blad": False},
                          {"ts": 5_000.0, "rodzaj": "jarvo", "nowy": False, "blad": False},
                          {"ts": 9_000.0, "rodzaj": "jarvo-daily-brief", "nowy": True, "blad": False}]
    assert k["najnowszy"] == 9_500.0 and {x["rodzaj"] for x in k["rodzaje"]} == {"jarvo-daily-brief", "jarvo"}
    assert a.kalendarz(9_400, 9_600)["wpisy"][0]["blad"] is True


@pytest.mark.parametrize("pusty", [True, False])
def test_raport_po_chwilowym_braku_odczytu_bez_zmiany_katalogu(arch, monkeypatch, pusty):
    a, dane, zegar = arch
    tresc = _agent("Patrol", "jarvo-patrol", "Po awarii")
    p = _zapisz(dane, "jarvo-patrol", "a", "" if pusty else tresc, 500)
    _zapisz(dane, "jarvo-patrol", "b", _agent("Patrol", "jarvo-patrol", "Gotowy"), 600)
    odczyt = type(p).read_text
    wyslane = []

    def otworz(plik, *args, **kwargs):
        if plik == p and not pusty:
            raise PermissionError("chwilowa blokada")
        return odczyt(plik, *args, **kwargs)

    def przekaz(raporty):
        wyslane.extend(r["tekst"] for r in raporty)

    with monkeypatch.context() as m:
        m.setattr(type(p), "read_text", otworz)
        a.runda(przekaz)
    assert wyslane == ["Gotowy"]
    if pusty:
        p.write_text(tresc, encoding="utf-8")
    zegar[0] += 31
    a.runda(przekaz)
    zegar[0] += 31
    a.runda(przekaz)
    assert wyslane == ["Gotowy", "Po awarii"]


def test_runda_co_30_s_z_nowymi(arch):
    a, dane, zegar = arch
    _zapisz(dane, "jarvo-daily-brief", "b1", _agent("Poranny brief", "jarvo-daily-brief", "Brief"), 500)
    zegar[0] = 2000.0
    r = a.runda()
    assert r["nieprzeczytane"] == 1 and r["nowe"][0]["nazwa"] == "PORANNY BRIEF" and "tekst" not in r["nowe"][0]
    _zapisz(dane, "jarvo-daily-brief", "b2", _agent("Poranny brief", "jarvo-daily-brief", "Brief 2"), 600)
    zegar[0] = 2010.0
    assert a.runda() is None                         # przed upływem 30 s nic nie czyta
    zegar[0] = 2031.0
    assert a.runda()["nieprzeczytane"] == 1          # drugi brief dnia: ta sama karta Jarva
    zegar[0] = 2070.0
    assert a.runda() is None                         # nic nowego: brak zdarzenia


class Hub:
    def __init__(self):
        self.zdarzenia = []

    def nadaj(self, typ, dane, **_kw):
        self.zdarzenia.append((typ, dane))


def test_trasy(arch):
    fastapi = pytest.importorskip("fastapi")
    from fastapi.testclient import TestClient
    a, dane, _ = arch
    _zapisz(dane, "jarvo-daily-brief", "b1", _agent("Poranny brief", "jarvo-daily-brief", "Brief"), 500)
    _zapisz(dane, "jarvo-patrol", "p1", _agent("Patrol floty", "jarvo-patrol", "Patrol"), 400)
    a.zbierz()
    hub, router = Hub(), fastapi.APIRouter()
    R.dolacz(router, archiwum=a, hub=hub)
    app = fastapi.FastAPI()
    app.include_router(router)
    c = TestClient(app)
    d = c.get("/raporty").json()
    assert [r["nazwa"] for r in d["raporty"]] == ["PORANNY BRIEF", "JARVO"] and d["nieprzeczytane"] == 1
    assert [r["nazwa"] for r in c.get("/raporty", params={"rodzaj": "jarvo-patrol"}).json()["raporty"]] == ["JARVO"]
    assert [r["nazwa"] for r in c.get("/raporty", params={"rodzaj": "jarvo"}).json()["raporty"]] == ["JARVO"]
    assert c.get("/raporty", params={"rodzaj": "../x"}).json()["blad"]["kod"] == "zle_dane"
    assert c.get("/raporty", headers={"Sec-Fetch-Site": "cross-site"}).status_code == 403
    r = c.post("/raporty/przeczytane", content=json.dumps({"do": 500}))
    assert r.json() == {"nieprzeczytane": 1, "przeczytane_do": 500.0}
    assert hub.zdarzenia == [("raporty.licznik", {"nieprzeczytane": 1, "przeczytane_do": 500.0})]
    assert c.post("/raporty/przeczytane", content="[]").status_code == 422
    assert c.post("/raporty/przeczytane", content=json.dumps({"do": "jutro"})).status_code == 422
    k = c.get("/raporty/kalendarz", params={"od": 0, "do": 86_400}).json()
    assert [w["rodzaj"] for w in k["wpisy"]] == ["jarvo", "jarvo-daily-brief"]
    assert c.get("/raporty/kalendarz", params={"od": 0, "do": 90 * 86_400}).json()["blad"]["kod"] == "zle_dane"
    assert c.get("/raporty/kalendarz", params={"od": 0, "do": 86_400}, headers={"Sec-Fetch-Site": "cross-site"}).status_code == 403
    d = c.get("/raporty", params={"od": 450, "przed": 600}).json()
    assert [r["nazwa"] for r in d["raporty"]] == ["PORANNY BRIEF"] and d["poprzedni"] == 400.0 and d["nastepny"] is None

    # Przegląd: karta Jarva (patrol bez uwag w „Stan systemu”), oznaczenie z licznikiem do wszystkich kart
    p = c.get("/raporty/przeglad", params={"od": 0, "przed": 86_400}).json()
    assert [k["klucz"] for k in p["karty"]] == ["jarvo"] and [s["nazwa"] for s in p["system"]] == ["JARVO"]
    assert (p["razem"], p["zostalo"]) == (1, 1)
    ids = [r["id"] for r in p["karty"][0]["raporty"]]
    assert c.post("/raporty/przeglad", content=json.dumps({"ids": ids, "stan": "gotowe"})).json() == {
        "nieprzeczytane": 0, "oznaczone": 1}
    assert hub.zdarzenia[-1] == ("raporty.licznik", {"nieprzeczytane": 0, "przeglad": True})
    for zle in ({"ids": ids, "stan": "zrobione"}, {"ids": [], "stan": "gotowe"}, {"ids": "x", "stan": "gotowe"},
                {"ids": [1], "stan": "gotowe"}, {"ids": ["x"] * 101, "stan": "gotowe"}, {"stan": "gotowe"}, []):
        assert c.post("/raporty/przeglad", content=json.dumps(zle)).status_code == 422, zle
    assert c.get("/raporty/przeglad", params={"od": 0, "przed": 3 * 86_400}).json()["blad"]["kod"] == "zle_dane"
    assert c.get("/raporty/przeglad", params={"od": 0, "przed": 86_400}, headers={"Sec-Fetch-Site": "cross-site"}).status_code == 403


# ------------------------------------------------------------------------------------------- przegląd dnia
def _w(rid, profil, rodzaj, ts, stan="info", przeglad=None):
    return {"id": rid, "profil": profil, "rodzaj": rodzaj, "nazwa": rodzaj, "ts": ts, "stan": stan, "przeglad": przeglad}


def test_karty_dnia_kolejnosc_scalanie_i_stan_systemu():
    """7.12 właściciel: „czemu są dwa Workouty, co to świeżość wiedzy, ma być po kolei”. Dzień z prawdziwymi rutynami:
    karta na agenta, kolejność brief → decyzje → problemy → raporty, kontrole systemu bez uwag poza kartami."""
    raporty = [
        _w("wd", "jarvo-workout", "workout-dzien", 21.5),
        _w("wt", "jarvo-workout", "workout-tydzien", 20.0),
        _w("bs", "jarvo-bigshort", "bigshort-terminy", 8.6),
        _w("bp", "jarvo-bigshort", "b56a7a0ecfd5", 9.0),
        _w("hr", "jarvo-hacker", "hacker-terminy", 8.9, "decyzja"),
        _w("sj", "jarvo-stevejobs", "stevejobs-raport", 9.1, "decyzja"),
        _w("br", "jarvo", "jarvo-daily-brief", 7.8, "decyzja"),
        _w("pt1", "jarvo", "jarvo-patrol", 12.0, "ok"),
        _w("pt2", "jarvo", "jarvo-patrol", 18.0, "decyzja"),        # patrol z pytaniem: dołącza do karty Jarva
        _w("sw", "jarvo", "jarvo-knowledge-freshness", 9.3),
        _w("nw", "jarvo", "jarvo-new-versions", 7.2, "problem"),     # kontrola z problemem: też na karcie Jarva
        _w("lw", "jarvo-lowca", "lowca-raport", 10.0, "problem"),
    ]
    d = R.karty_dnia(raporty)
    assert [(k["klucz"], k["rodzaj"]) for k in d["karty"]] == [
        ("jarvo", "brief"), ("jarvo-stevejobs", "decyzja"), ("jarvo-hacker", "decyzja"), ("jarvo-lowca", "problem"),
        ("jarvo-workout", "raport"), ("jarvo-bigshort", "raport")]
    karty = {k["klucz"]: [r["id"] for r in k["raporty"]] for k in d["karty"]}
    assert karty["jarvo"] == ["br", "pt2", "nw"]                    # brief na wierzchu, reszta od najnowszego
    assert karty["jarvo-workout"] == ["wd", "wt"] and karty["jarvo-bigshort"] == ["bp", "bs"]
    assert [r["id"] for r in d["system"]] == ["pt1", "sw"]          # od najnowszego
    assert all(k["zostalo"] for k in d["karty"])
    # karta z decyzją przejrzaną, która wróciła z nowym raportem: rodzaj z nieprzejrzanych, nadal do przejrzenia
    wrocila = R.karty_dnia([_w("h1", "jarvo-hacker", "hacker-terminy", 8.0, "decyzja", "gotowe"),
                            _w("h2", "jarvo-hacker", "hacker-terminy", 15.0)])["karty"][0]
    assert (wrocila["rodzaj"], wrocila["zostalo"]) == ("raport", True)
    przejrzana = R.karty_dnia([_w("h1", "jarvo-hacker", "hacker-terminy", 8.0, "decyzja", "pominiete")])["karty"][0]
    assert (przejrzana["rodzaj"], przejrzana["zostalo"]) == ("decyzja", False)
    assert R.karty_dnia([]) == {"karty": [], "system": []}


def test_przeglad_oznaczenia_i_licznik_kart(arch, monkeypatch):
    """Gotowe i pominięte zapisane na serwerze per raport (telefon i komputer widzą tę samą kolejkę), „Cofnij”,
    nowy raport agenta po „Gotowe” wraca jako karta; licznik = dzisiejsze karty do przejrzenia."""
    monkeypatch.setattr(R.time, "localtime", lambda t=None: R.time.gmtime(t))   # dzień liczony w UTC: test bez strefy
    monkeypatch.setattr(R.time, "mktime", lambda t: __import__("calendar").timegm(t))
    a, dane, zegar = arch
    dzien = 20 * 86_400                                                       # północ dnia testu (UTC)
    h = lambda godz: dzien + godz * 3600
    zegar[0] = h(23)
    _zapisz(dane, "jarvo-daily-brief", "b1", _agent("Poranny brief", "jarvo-daily-brief", BRIEF), h(7.8))
    _zapisz(dane, "workout-dzien", "wd", _agent("Workout: podsumowanie dnia", "workout-dzien", WORKOUT), h(21.5), profil="jarvo-workout")
    _zapisz(dane, "workout-tydzien", "wt", _agent("Workout: podsumowanie tygodnia", "workout-tydzien", "SEDNO: +35,5 XP w tygodniu."),
            h(20), profil="jarvo-workout")
    _zapisz(dane, "jarvo-knowledge-freshness", "sw", _skrypt("Świeżość wiedzy", "x", "\n---\n\nSkarbiec: 6 notatek do przejrzenia\n"), h(9.3))
    _zapisz(dane, "jarvo-daily-brief", "b0", _agent("Poranny brief", "jarvo-daily-brief", BRIEF), h(7.8) - 86_400)   # wczoraj
    a.zbierz()
    assert a.licznik()["nieprzeczytane"] == 2
    p = a.przeglad(dzien, dzien + 86_400)
    assert [(k["klucz"], len(k["raporty"])) for k in p["karty"]] == [("jarvo", 1), ("jarvo-workout", 2)]
    assert [s["nazwa"] for s in p["system"]] == ["JARVO"] and (p["razem"], p["zostalo"]) == (2, 2)
    assert [r["nazwa"] for r in p["karty"][1]["raporty"]] == ["WORKOUT", "WORKOUT"]
    assert R.nazwa_raportu("jarvo-hacker", "hacker-terminy") == "HACKER"
    assert R.nazwa_raportu("jarvo-stevejobs", "stevejobs-raport") == "STEVEJOBS"
    assert R.nazwa_raportu("jarvo-bigshort", "b56a7a0ecfd5") == "BIGSHORT"
    assert R.nazwa_raportu("jarvo-scientist", "scientist-raport") == "SCIENTIST"
    assert R.nazwa_raportu("jarvo", "jarvo-daily-brief") == "PORANNY BRIEF"
    brief, workout = p["karty"]
    assert a.oznacz([r["id"] for r in brief["raporty"]], "gotowe") == {"nieprzeczytane": 1, "oznaczone": 1}
    assert a.oznacz([r["id"] for r in workout["raporty"]], "pominiete")["nieprzeczytane"] == 0
    p = a.przeglad(dzien, dzien + 86_400)
    assert [k["zostalo"] for k in p["karty"]] == [False, False] and p["zostalo"] == 0
    assert {r["przeglad"] for r in p["karty"][1]["raporty"]} == {"pominiete"}
    # w Historii: stan przeglądu przy raporcie, przejrzany nie jest „nowy”
    dzis = a.lista(od=dzien, przed=dzien + 86_400)["raporty"]
    assert {(r["rodzaj"], r["przeglad"], r["nowy"]) for r in dzis} >= {("jarvo-daily-brief", "gotowe", False),
                                                                      ("jarvo-knowledge-freshness", None, True)}
    # „Cofnij” zdejmuje oznaczenie: karta wraca do kolejki
    assert a.oznacz([r["id"] for r in workout["raporty"]], None)["nieprzeczytane"] == 1
    a.oznacz([r["id"] for r in workout["raporty"]], "gotowe")
    # nowy raport agenta po „Gotowe”: karta wraca z samym nowym raportem do przejrzenia
    _zapisz(dane, "workout-dzien", "wd2", _agent("Workout: podsumowanie dnia", "workout-dzien", "SEDNO: wpis z wieczora."),
            h(22.5), profil="jarvo-workout")
    a.zbierz()
    assert a.licznik()["nieprzeczytane"] == 1
    karta = a.przeglad(dzien, dzien + 86_400)["karty"][1]
    assert karta["zostalo"] and [r["id"] for r in karta["raporty"] if not r["przeglad"]] == ["jarvo-workout/workout-dzien/wd2"]
    # następny dzień: wczorajsze karty nie liczą się do licznika
    zegar[0] = h(30)
    assert a.licznik()["nieprzeczytane"] == 0
    assert a.oznacz(["nie-ma-takiego"], "gotowe")["oznaczone"] == 0

# ------------------------------------------------------------------------------------------- streszczenie
# prawdziwe raporty z archiwum (kopia raporty.db z 3.12, skrócone): sedno, punkty, stan i decyzje bez bloku SEDNO
BRIEF = """☀️ Brief B-2026-12-03 · Dzień dobry. Stan floty:
Gotowe od wczoraj: 60 zadań zamkniętych, żadne zadanie nie stoi zablokowana; misje AssemblyAI, InstaBox i lanmao domknięte 27.11.
W toku: pomiar kosztu kontekstu zadań u mnie, porównanie wyników z 30.11.
Czeka na Ciebie (4 decyzje):
1. Zasada „długie zadanie zapisuje postęp i wznawia, nie rusza od zera”. Rekomenduję tak. (z B-2026-12-02/1)
2. Pomijać identyczne polecenie, gdy jego zadanie trwa, i odpowiadać „już robię”. Rekomenduję tak. (z B-2026-12-02/2)
3. Sprawdzać link do podglądu testem 200 z zewnątrz, zanim wyślę go klientowi. Rekomenduję tak. (z B-2026-12-02/3)
4. 🛠 Zbudować katalog darmowego compute dla Sherlocka: 1.12 dwa razy prosiłeś o research maszyn. Rekomenduję tak.
Agenci biznesowi: Jarodev i Translator nie mają założonego lejka, obie rutyny dzienne wstrzymane.
Dziś w planie: 08:30 raport hackathonów, 08:35 finansowania, 08:45 ofert pracy.
Odpowiedz np. „1 ok, 2 nie”."""
HACKER = """**Raport 3.12 08:55 (czas polski). Rejestracji do zrobienia: 0. Zapisani: 44.**

**Pilne (72 h)**
- **Kiroween 2026**: [kiroween.devpost.com](https://kiroween.devpost.com/) · 100 000 USD · **submisja 4.12 23:00 (38 h)**
- **Agent Stack 48 (LabLab)**: [lablab.build](https://lablab.build/x) · krok 5.12: kod z maila nie wchodzi.

**Jesteśmy zapisani (44)**: nowy w tej turze:
- **MetaMorph x TapNow Winter Activation**, [metamorph-award.com](https://metamorph-award.com/tapnow-activation)

**Do zapisu (0)**: wszystkie 5 pozycji z listy rozstrzygnięte w tej turze:
- Cascade Greenlight: blokada: obowiązkowy profil LinkedIn, którego flota nie ma.

**Decyzje dla JARO**
1. Kiroween: potwierdzasz odpuszczenie submisji, czy mam zamówić Kiro CLI i bić MVP na ~30 h?
2. Halo: czy masz dostęp do skrzynki jaro@jarvo.pl, żeby potwierdzić maila Luma?"""
STEVEJOBS = """**Zaaplikowane (0, dziś 0)**: nie udało się wysłać żadnej aplikacji w tej turze; wszystkie wysyłki zatrzymały się na formularzach.

**Odpowiedzi i rozmowy (0)**: skrzynka sprawdzona na telefonie first: brak maili od rekruterów.

**Do aplikacji (437)**: najlepsze trzy:
- `aef34fc231` [10/10] Spotter Labs: Remote Backend Django Engineer https://himalayas.app/x

**Blokady (603: region ze źródła 597, inne 6)**, z tej tury:
- `2679725e0f` Vecten: formularz Workable wypełniony w całości, Cloudflare challenge.

**Zbieranie:** 19 źródeł, 0 błędów; nowe 234 (95 z blokadą regionu), znane 624, wygasłych 0.

**Do decyzji (1 pytanie):** hasło aplikacji Gmail nie działa (IMAP: AUTHENTICATIONFAILED). Czy odnowić to hasło?"""
BIGSHORT = """Finansowanie do wzięcia teraz: enigma-labz
1. [Nebius AI Builder Program](https://dev.nebius.com/x) · kredyty · ? · equity 0% · nabór ciągły · ocena 9: inference.
Finansowanie do wzięcia teraz: jarvo
1. [Solo Founders Program](https://solofounders.com/program) · akcelerator · 100 000 USD · ocena 9: solo founder.
Nasze aplikacje:
- [NeurIPS 2026 Repro Hackathon](https://huggingface.co/x) · enigma-labz · **przygotowanie**
- [Cloudflare for Startups](https://cloudflare.com/x) · jarvo · **przygotowanie**
Kalendarz: /home/jaro/.local/share/jarvo/dane/jarvo/workspaces/jarvo-bigshort/out/KALENDARZ.md (telefon: finansowanie.ics)
Trackery finansowania: 305 kandydatów spoza bazy, pierwszy raz dziś 0; w bazie z innym terminem 1."""
PATROL = "Zadanie katalogów zamknięta zgodnie z poleceniem: Web nic nie zgłasza. Nie robiłem nic więcej przy katalogach."
WORKOUT = """🎮 **Dzień 2026-12-03: +35,5 XP**
⭐ Poziom 1 Nowicjusz ▰▱▱▱▱▱▱▱▱▱ 36 XP · do poziomu 2 brakuje 204 XP
🔥 Seria 1 dzień · rekord 1 · ❄️ zamrożenia 0
🏅 Nowa odznaka: Sauna 🥉 brąz
📋 Misje: ⬜ cardio 15 min (10,1/15) · ⬜ siła 6 serii (0/6) · ⬜ sen 7,5 h (0/7,5)
👉 Na jutro: ustaw profil, żeby cele kcal i białka liczyły się same."""


def test_streszczenie_z_heurystyki_na_prawdziwych_raportach():
    s = R.streszczenie(BRIEF)
    assert s["sedno"] == "Gotowe od wczoraj: 60 zadań zamkniętych, żadne zadanie nie stoi zablokowana."
    assert (s["stan"], s["decyzje"], len(s["pytania"]), s["od"]) == ("decyzja", 4, 4, 0)
    assert s["pytania"][3].startswith("🛠 Zbudować katalog") and s["pomin"] == [3, 4, 5, 6, 7]
    assert s["pytania"][0] == "Zasada „długie zadanie zapisuje postęp i wznawia, nie rusza od zera”. Rekomenduję tak."
    assert s["punkty"] == [{"etykieta": "W toku", "wartosc": "pomiar kosztu kontekstu zadań u mnie"},
                           {"etykieta": "Agenci biznesowi", "wartosc": "Jarodev i Translator nie mają założonego lejka"},
                           {"etykieta": "Dziś w planie", "wartosc": "08:30 raport hackathonów"}]
    s = R.streszczenie(HACKER)
    assert s["sedno"] == "Rejestracji do zrobienia: 0 · Zapisani: 44"          # tytuł „Raport 3.12 08:55” pominięty
    assert [(p["etykieta"], p["wartosc"]) for p in s["punkty"]] == [
        ("Pilne (72 h)", "2"), ("Jesteśmy zapisani", "44"), ("Do zapisu", "0")]
    assert (s["stan"], s["decyzje"]) == ("decyzja", 2) and s["pytania"][1].startswith("Halo: czy masz dostęp")
    s = R.streszczenie(STEVEJOBS)
    assert s["sedno"] == "Zaaplikowane (0, dziś 0): nie udało się wysłać żadnej aplikacji w tej turze."
    assert [(p["etykieta"], p["wartosc"]) for p in s["punkty"]] == [
        ("Odpowiedzi i rozmowy", "0"), ("Do aplikacji", "437"), ("Blokady", "603")]
    assert (s["stan"], s["decyzje"]) == ("decyzja", 1) and s["pytania"] == [
        "hasło aplikacji Gmail nie działa (IMAP: AUTHENTICATIONFAILED). Czy odnowić to hasło?"]
    s = R.streszczenie(BIGSHORT)
    assert s["sedno"] == "Finansowanie do wzięcia teraz: enigma-labz" and s["stan"] == "info"
    assert [(p["etykieta"], p["wartosc"]) for p in s["punkty"]] == [           # ścieżka pliku to nie wartość
        ("Finansowanie do wzięcia teraz", "jarvo"), ("Nasze aplikacje", "2"), ("Trackery finansowania", "305 kandydatów spoza bazy")]
    s = R.streszczenie(PATROL)
    assert s["sedno"] == "Zadanie katalogów zamknięta zgodnie z poleceniem: Web nic nie zgłasza." and s["stan"] == "ok"
    assert R.streszczenie("Patrol: naprawione.\nDo decyzji: zgoda na nowe konto Bing, bez niej stoję.")["decyzje"] == 1
    s = R.streszczenie(WORKOUT)
    assert s["sedno"] == "Dzień 2026-12-03: +35,5 XP" and s["stan"] == "info"      # emoji i markdown poza sednem
    assert s["punkty"][:2] == [{"etykieta": "Nowa odznaka", "wartosc": "Sauna brąz"},
                               {"etykieta": "Misje", "wartosc": "cardio 15 min (10,1/15)"}]
    s = R.streszczenie("Traceback (most recent call last):\n  File \"swiezosc.py\", line 3\nKeyError: 'reviewed'", blad=True)
    assert (s["sedno"], s["stan"], s["punkty"]) == ("KeyError: 'reviewed'", "problem", [])
    assert R.streszczenie("") == {"sedno": "", "punkty": [], "stan": "info", "decyzje": 0, "pytania": [], "od": 0, "pomin": []}


def test_streszczenie_z_bloku_konwencji():
    """Blok rutyny (kontrakt floty p. 18): „SEDNO:” (1 zdanie) i do trzech „• etykieta: wartość”; szczegóły od pierwszej
    linii za blokiem, decyzje dalej liczone ze szczegółów."""
    tekst = ("**SEDNO:** +35,5 XP dziś, seria 1 dzień. Drugie zdanie nie trafia do sedna.\n• poziom: 1 Nowicjusz, 36 XP\n• misje: 0 z 3\n"
             "• rada: dokończ „cardio co najmniej 15 min”\n\n🏅 Nowa odznaka: Sauna brąz\nDo decyzji: ustawić profil?")
    s = R.streszczenie(tekst)
    assert s["sedno"] == "+35,5 XP dziś, seria 1 dzień." and s["od"] == 5 and (s["stan"], s["decyzje"]) == ("decyzja", 1)
    assert s["punkty"] == [{"etykieta": "poziom", "wartosc": "1 Nowicjusz, 36 XP"}, {"etykieta": "misje", "wartosc": "0 z 3"},
                           {"etykieta": "rada", "wartosc": "dokończ „cardio co najmniej 15 min”"}]
    szesc = "SEDNO: x\n" + "".join(f"• p{i}: {i}\n" for i in range(6)) + "reszta"
    s = R.streszczenie(szesc)
    assert len(s["punkty"]) == 3 and "\n".join(szesc.splitlines()[s["od"]:]) == "• p3: 3\n• p4: 4\n• p5: 5\nreszta"
    assert R.streszczenie("SEDNO:\nNic nowego.")["sedno"] == "Nic nowego."    # pusty SEDNO = bez bloku, heurystyka


def test_streszczenie_w_archiwum_przy_zapisie_i_leniwie(arch):
    a, dane, _ = arch
    _zapisz(dane, "jarvo-daily-brief", "b1", _agent("Poranny brief", "jarvo-daily-brief", BRIEF), 1_000)
    _zapisz(dane, "workout-dzien", "w1", _agent("Workout", "workout-dzien", "SEDNO: +10 XP dziś.\n• misje: 1 z 3\n\nSzczegóły"),
            2_000, profil="jarvo-workout")
    a.zbierz()
    lista = a.lista()["raporty"]
    assert [(r["stan"], r["decyzje"], r["sedno"]) for r in lista] == [
        ("info", 0, "+10 XP dziś."), ("decyzja", 4, R.streszczenie(BRIEF)["sedno"])]
    assert lista[0]["szczegoly"] == "Szczegóły" and "streszczenie" not in lista[0]
    # treść bez sekcji decyzji (pytania widok pokazuje nad nią), reszta bez zmian
    assert lista[1]["szczegoly"] == "\n".join(l for i, l in enumerate(BRIEF.splitlines()) if not 3 <= i <= 7)
    assert lista[0]["tekst"].startswith("SEDNO:")                              # cały tekst do kopiowania i rozmowy
    # archiwum sprzed streszczeń: kolumna dochodzi przy otwarciu, stary wiersz liczy się przy odczycie i zostaje zapisany
    import sqlite3
    stary = a.plik.with_name("stary.db")
    db = sqlite3.connect(stary)
    db.executescript("CREATE TABLE raporty (id TEXT PRIMARY KEY, profil TEXT NOT NULL, rodzaj TEXT NOT NULL, nazwa TEXT NOT NULL,"
                     " ts REAL NOT NULL, tekst TEXT NOT NULL, blad INTEGER NOT NULL DEFAULT 0);")
    db.execute("INSERT INTO raporty VALUES ('jarvo/jarvo-patrol/p1', 'jarvo', 'jarvo-patrol', 'Patrol floty', 5, ?, 0)", (PATROL,))
    db.execute("INSERT INTO raporty VALUES ('jarvo/x/e1', 'jarvo', 'x', 'X', 4, 'KeyError: x', 1)")
    db.commit()
    db.close()
    b = R.Archiwum(dane, stary)
    assert [(r["stan"], r["sedno"]) for r in b.lista()["raporty"]] == [
        ("ok", "Zadanie katalogów zamknięta zgodnie z poleceniem: Web nic nie zgłasza."), ("problem", "KeyError: x")]
    zapis = json.loads(sqlite3.connect(stary).execute("SELECT streszczenie FROM raporty WHERE rodzaj = 'jarvo-patrol'").fetchone()[0])
    assert zapis["w"] == R.WERSJA_STRESZCZENIA and zapis["stan"] == "ok"
