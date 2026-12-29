"""Brief: prawdziwe archiwum, router, wątki profili i kolejka; bez uruchamiania bramy modeli."""
import asyncio
import datetime as dt
import os
import sqlite3
import time
from concurrent.futures import ThreadPoolExecutor
from types import SimpleNamespace

import pytest
from fastapi import FastAPI
from fastapi.testclient import TestClient

from conftest import load_script

rp = load_script("hq/plugin/raporty.py", "test_brief_raporty")
rz = load_script("hq/plugin/rozmowy.py", "test_brief_rozmowy")
pr = load_script("hq/plugin/przebiegi.py", "test_brief_przebiegi")
ss = load_script("hq/plugin/strumien.py", "test_brief_strumien")
URL = "/raporty/brief"


def raport(a, tekst, stem="rano", profil="jarvo-sklep", ts=None):
    zadanie = "jarvo-daily-brief" if profil == "jarvo" else "dostawy"
    p = a.dane / "profiles" / profil / "cron" / "output" / zadanie / (stem + ".md")
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_text("# Cron Job: Plan\n\n## Response\n\n" + tekst, encoding="utf-8")
    ts = ts or a.zegar() - 10
    os.utime(p, (ts, ts))


@pytest.fixture
def panel(tmp_path):
    poczatek, koniec = rp._granice_dnia(time.time())
    zegar = [poczatek + 36000]
    teraz = lambda: zegar[0]
    a = rp.Archiwum(tmp_path, tmp_path / "raporty.db", zegar=teraz)
    with ThreadPoolExecutor(max_workers=1) as petla:
        async def wykonaj(fn, *arg):
            return await asyncio.get_running_loop().run_in_executor(petla, fn, *arg)
        db = petla.submit(rz.Rozmowy, tmp_path / "rozmowy.db", teraz).result()
        db.migruj()
        db.zsynchronizuj_rozmowcow([{"klucz": "f:" + p, "profil": p} for p in ("jarvo", "jarvo-sklep")])
        hub = ss.Hub()
        rejestr = pr.Rejestr(db, None, hub, czytnik=None, agenci=None, kontekst=None, scalanie=None,
                             cialo=None, cialo_sha=None, blad_bramy=RuntimeError, zegar=teraz)
        sil = SimpleNamespace(db=db, hub=hub, rejestr=rejestr, dziala=lambda: True, wykonaj_fn=wykonaj)
        app = FastAPI()
        rp.dolacz(app, archiwum=a, silnik=lambda: sil, hub=hub)
        with TestClient(app) as c:
            yield SimpleNamespace(a=a, sil=sil, c=c, zegar=zegar, od=poczatek, do=koniec, app=app,
                                  wid=db.rozmowca("f:jarvo-sklep")["watek_id"])
        db.zamknij()
        if a._db:
            a._db.close()


def wydanie(p):
    return p.c.get(URL, params={"od": p.od, "przed": p.do}).raise_for_status().json()


@pytest.mark.parametrize("tytul,pytanie", [("## Questions", "Approve delivery"), ("Decyzje:", "Zatwierdzasz dostawę")])
def test_duza_partia_i_pelny_raport(panel, tytul, pytanie):
    p = panel
    tekst = tytul + "\n" + "\n\n".join(f"{i}. {pytanie} {i}?" for i in range(1, 121))
    raport(p.a, tekst)
    for i in range(105):
        raport(p.a, f"Summary: Delivery {i} confirmed.", str(i))
    p.a.zbierz()
    b = wydanie(p)
    assert len(b["raporty"]) == 106
    assert [s["pytanie"] for s in b["sprawy"]] == [f"{pytanie} {i}?" for i in range(1, 121)]
    assert b["raporty"][b["sprawy"][6]["raport"]]["tekst"] == tekst
    assert p.c.get(URL, params={"od": p.od, "przed": p.do}, headers={"Sec-Fetch-Site": "cross-site"}).status_code == 403


def dawny_brief(p):
    with sqlite3.connect(p.a.plik) as db:
        db.execute("CREATE TABLE briefy_odpowiedzi (dzien TEXT, sprawa INTEGER, pytanie TEXT, tresc TEXT, "
                   "odp TEXT, at REAL, klucz TEXT, PRIMARY KEY (dzien, sprawa, pytanie))")
        db.execute("CREATE TABLE raporty (id TEXT PRIMARY KEY, profil TEXT, rodzaj TEXT, nazwa TEXT, ts REAL, "
                   "tekst TEXT, blad INTEGER, streszczenie TEXT)")
        db.execute("INSERT INTO raporty VALUES ('jarvo-sklep/dostawy/rano','jarvo-sklep','dostawy','Plan',"
                   "?, 'Pytania:\n1. Kiedy wysyłka?', 0, NULL)", (p.od - 60,))
        for i in (0, 1):
            db.execute("INSERT INTO briefy_odpowiedzi VALUES (?,42,'Kiedy wysyłka?',"
                       "'{\"pl\":\"Kiedy wysyłka?\",\"en\":\"When to ship?\"}','W piątek.',?,'k1')",
                       (dt.date.fromtimestamp(p.od - i * 3600).isoformat(), p.od + 60))


def test_historia_odpowiedzi_ze_starej_bazy_bez_wznowienia_sprawy(panel):
    p = panel
    dawny_brief(p)
    raport(p.a, "Pytania:\n1. Kiedy wysyłka?", ts=p.od - 60)
    p.a.zbierz()
    assert not p.a.brief(*rp._granice_dnia(p.od - 60))["archiwum"]
    for _ in range(2):
        dzis = wydanie(p)
        assert not dzis["sprawy"]
        assert dzis["archiwum"] == [{"pl": "Kiedy wysyłka?", "en": "When to ship?",
                                       "tekst": "W piątek.", "ts": p.od + 60}]
        assert p.a._db.execute("SELECT count(*) FROM briefy_odpowiedzi").fetchone()[0] == 2
        p.a._db.close()
        p.a._db = None
    raport(p.a, "Questions:\n1. Where to ship?", "nowe")
    p.a.zbierz()
    assert [s["pytanie"] for s in wydanie(p)["sprawy"]] == ["Where to ship?"]
    assert not p.sil.db.wpisy(p.wid)


def test_historia_dnia_i_powrot_po_przerwaniu(panel):
    p = panel
    raport(p.a, "Pytania:\n1. Pilne: wysłać ofertę?\n2. Którą trasą?\n3. Wybrać opakowanie?")
    p.a.zbierz()
    a, b, c = wydanie(p)["sprawy"]
    assert a["pilne"] and not b["pilne"]
    p.c.post(URL, json={"sprawa": a["id"], "raport": a["raport"], "nr": 1, "akcja": "wyslij", "tekst": "Tak, dzisiaj."}).raise_for_status()
    p.c.post(URL, json={"sprawa": b["id"], "raport": b["raport"], "nr": 1, "akcja": "jutro"}).raise_for_status()
    p.c.post(URL, json={"sprawa": c["id"], "raport": c["raport"], "nr": 1, "akcja": "zamknij"}).raise_for_status()
    p.c.post(URL + "/miejsce", json={"od": p.od, "profil": "jarvo-sklep"}).raise_for_status()
    stary = wydanie(p)
    assert [s["stan"] for s in stary["sprawy"]] == ["w_toku", "jutro", "zamknij"]
    pid = stary["sprawy"][0]["kroki"][0]["przebieg"]
    p.zegar[0] = p.do + 3600
    p.sil.db.zmien_przebieg(pid, stan="przerwane", zakonczony_at=p.do)
    raport(p.a, "Dzisiejsze ceny.", stem="nowy", profil="jarvo")
    p.a.zbierz()
    jutro = rp._granice_dnia(p.zegar[0])
    p.a.runda()
    nowe = p.a.brief(*jutro)
    assert [s["stan"] for s in nowe["sprawy"]] == ["przerwane", "otwarte"]
    assert stary["profil"] == "jarvo-sklep" and not nowe["profil"]
    p.c.post(URL, json={"sprawa": a["id"], "raport": a["raport"], "nr": 2, "akcja": "wyslij",
                       "tekst": "Send it again.", "jezyk": "en"}).raise_for_status()
    drugi = p.a.brief(*jutro)["sprawy"][0]["kroki"]
    assert [k["tekst"] for k in drugi] == ["Tak, dzisiaj.", "Send it again."]
    assert "Morning brief" in p.sil.db.wpisy(p.wid)[-1]["tekst"]
    p.sil.czytnik = SimpleNamespace(odpowiedz_tury=lambda profil, sesje, mid: "Sent at 09:00.")
    p.sil.db.zmien_przebieg(drugi[-1]["przebieg"], stan="gotowe", user_msg_id=7, sesja_id="test", zakonczony_at=p.zegar[0])
    p.a.runda()
    po = rp.Archiwum(p.a.dane, p.a.plik, zegar=p.a.zegar)
    zakonczona = po.brief(*jutro)["sprawy"][0]
    assert zakonczona["stan"] == "gotowe" and zakonczona["kroki"][-1]["wynik"] == "Sent at 09:00."
    assert po.brief(p.od, p.do) == {**stary, "dzis": False}
    p.zegar[0] = jutro[1] + 30
    assert [s["id"] for s in po.brief(*rp._granice_dnia(p.zegar[0]))["sprawy"]] == [b["id"]]
    po._db.close()


@pytest.mark.parametrize("wynik", ["", "Nie udało mi się wysłać. Potrzebuję dostępu.", "I could not finish.", "Which address?"])
def test_sama_zakonczona_tura_nie_zamyka_sprawy(panel, wynik):
    p = panel
    raport(p.a, "Question: Send the quote?")
    p.a.zbierz()
    s, = wydanie(p)["sprawy"]
    p.c.post(URL, json={"sprawa": s["id"], "raport": s["raport"], "nr": 1, "akcja": "wyslij", "tekst": "Send it."}).raise_for_status()
    pid = wydanie(p)["sprawy"][0]["kroki"][0]["przebieg"]
    p.sil.czytnik = SimpleNamespace(odpowiedz_tury=lambda profil, sesje, mid: wynik)
    p.sil.db.zmien_przebieg(pid, stan="gotowe", user_msg_id=9, sesja_id="test", zakonczony_at=p.zegar[0])
    p.a.runda()
    assert wydanie(p)["sprawy"][0]["stan"] == "niedokonczone"


@pytest.mark.parametrize("awaria", ["zlec", "oglos_zlecenia"])
def test_ponowienie_po_awarii_przed_i_po_zatwierdzeniu(panel, monkeypatch, awaria):
    p = panel
    raport(p.a, "Questions:\n- Send the order to @jarvo?")
    p.a.zbierz()
    s, = wydanie(p)["sprawy"]
    polecenie = {"sprawa": s["id"], "raport": s["raport"], "nr": 1, "akcja": "wyslij", "tekst": "Yes", "jezyk": "en"}
    def przerwij(*args, **kw):
        raise sqlite3.OperationalError("interrupted")
    with monkeypatch.context() as m:
        m.setattr(p.sil.rejestr, awaria, przerwij)
        assert p.c.post(URL, json=polecenie).status_code == 503
    assert len(p.sil.db.wpisy(p.wid)) == int(awaria == "oglos_zlecenia")
    p.a._db.close()
    p.a._db = None
    assert p.c.post(URL, json=polecenie).status_code == 200
    assert p.c.post(URL, json=polecenie).status_code == 200
    assert p.c.post(URL, json={**polecenie, "tekst": "No"}).status_code == 409
    wpis, = p.sil.db.wpisy(p.wid)
    przebieg, = p.sil.db.przebiegi_watku(p.wid)
    assert wpis["tekst"].endswith("\n\nYes") and wpis["adresaci"] == ["jarvo-sklep"]
    assert przebieg["wpis_id"] == wpis["id"] and przebieg["stan"] == "kolejka"
    assert not p.sil.db.wpisy(p.sil.db.rozmowca("f:jarvo")["watek_id"])
    krok, = wydanie(p)["sprawy"][0]["kroki"]
    assert krok["przebieg"] == przebieg["id"]


def test_przeniesiona_pozycja_wskazuje_nowy_wiersz_skarbca_bez_drugiej_karty(panel):
    b = load_script("profiles/jarvo/scripts/briefy.py", "test_brief_skarbiec")
    p = panel
    skarbiec = p.a.dane / "knowledge"
    skarbiec.mkdir()
    pierwszy = dt.datetime.fromtimestamp(p.zegar[0])
    dzis = dt.datetime.fromtimestamp(p.do + 36000)
    numer, nowy = f"B-{pierwszy:%Y-%m-%d}", f"B-{dzis:%Y-%m-%d}"
    raport(p.a, f"SEDNO: Brief {numer}.\nCzeka na Ciebie:\n7. Do kiedy?", f"{pierwszy:%Y-%m-%d_%H-%M-%S}", "jarvo")
    p.a.zbierz()
    dawna, = wydanie(p)["sprawy"]
    p.zegar[0] = dzis.timestamp()
    raport(p.a, f"SUMMARY: Brief {nowy}.\nWaiting for you:\n1. Which date? (from {numer}/7)\n2. Approve payment?",
           f"{dzis:%Y-%m-%d_%H-%M-%S}", "jarvo")
    p.a.zbierz()
    b.synchronizuj(skarbiec, p.a.dane / "profiles/jarvo/cron/output")
    dzien = rp._granice_dnia(p.zegar[0])
    karta, druga = p.a.brief(*dzien)["sprawy"]
    assert karta["id"] == dawna["id"] and karta["pytanie"] == "Which date?"
    assert druga["pytanie"] == "Approve payment?"
    decyzja = {"sprawa": karta["id"], "nr": 1, "akcja": "wyslij", "tekst": "2 days", "jezyk": "en"}
    assert p.c.post(URL, json={**decyzja, "raport": dawna["raport"]}).status_code == 409
    p.c.post(URL, json={**decyzja, "raport": karta["raport"]}).raise_for_status()
    wpis, = p.sil.db.wpisy(p.sil.db.rozmowca("f:jarvo")["watek_id"])
    assert b.odpowiedz_z_wiadomosci(wpis["tekst"], "", skarbiec, dzis) == (nowy, {nowy + "/1": "2 days"}, [nowy + "/2"])
    assert wydanie(p)["sprawy"] == [dawna]
