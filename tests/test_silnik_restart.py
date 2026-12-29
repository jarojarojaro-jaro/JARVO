"""Awarie pomiędzy zapisem panelu, przyjęciem przez bramę i potwierdzeniem wyniku."""
from __future__ import annotations

import asyncio
import sqlite3
import subprocess
import sys
import threading
import time
from types import SimpleNamespace

import pytest

import test_silnik_rozmow as T

M = T.M
AGENT = "test-e2e-a"


@pytest.fixture(params=[("Zapisz żółty", "Dodaj błękit", "Co dalej?"),
                        ("Save yellow", "Add blue", "What's next?")], ids=["pl", "en"])
def teksty(request):
    return request.param


@pytest.fixture
def swiat(tmp_path, monkeypatch):
    # Włączamy też rzeczywisty czujnik podagentów w silniku.
    monkeypatch.setattr(M, "podagenci_omp", T.load_script("hq/plugin/podagenci_omp.py"), raising=False)
    s = T.Swiat(tmp_path)
    yield s
    s.zamknij()


def wyslij(s, wid, tekst, klucz, **kw):
    r = s.wyslij(wid, "@teste2ea " + tekst, klucz=klucz, **kw)
    assert r.status_code == 202, r.text
    p, = r.json()["przebiegi"]
    return p["id"]


def sprawdz(s, wid, *pids):
    """Kolejność i tożsamość w obu bazach, nie liczba żądań HTTP (POST mógł wrócić z replayed)."""
    s.restart()
    wpisy = [w["id"] for w in s.sil.db.wpisy(wid) if w["rodzaj"] == "wlasciciel"]
    przebiegi = s.sil.db.przebiegi_watku(wid)
    assert [p["id"] for p in przebiegi] == list(pids)
    assert [p["wpis_id"] for p in przebiegi] == wpisy
    tury = [p for p in przebiegi if p["stan"] == "gotowe"]
    assert [p["run_id"] for p in tury] == [s.brama.idem[AGENT, p["idem"]][1] for p in tury]
    wiersze = [w["content"] for w in s.brama.wiersze(AGENT) if w["role"] == "user" and w["display_kind"] != "steer"]
    assert wiersze == [p["payload"]["tekst"] for p in tury]
    assert not s.sil.db.przebiegi_watku(wid, aktywne=True)


@pytest.mark.parametrize("po_zapisie", [False, True])
def test_awaria_procesu_na_granicy_transakcji(swiat, teksty, po_zapisie):
    """Proces ginie po INSERT, przed albo po COMMIT. Ponowiony Enter ma jeden wpis i jeden przebieg."""
    s = swiat
    out = s.nowy("@teste2ea " + teksty[0])
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    s.do_stanu(pid, "gotowe")
    sciezka = s.sil.sciezka_db
    s.sil.zamknij()
    kod = """
import os, sys
from hq.plugin.rozmowy import Rozmowy
_, plik, wid, tekst, po = sys.argv
db = Rozmowy(plik)
with db.zapis_wysylki():
    w = db.dodaj_wpis(wid, rodzaj='wlasciciel', tekst='@teste2ea ' + tekst, tresc=tekst,
                      adresaci=['test-e2e-a'], klucz='awaria-1')
    p = db.dodaj_przebieg(watek_id=wid, wpis_id=w['id'], agent='test-e2e-a', rola='rozmowa',
                          zrodlo='wlasciciel', payload={'prosba': tekst, 'obrazy': []})
    print(p['id'], flush=True)
    if po == '0':
        os._exit(51)
os._exit(52)
"""
    awaria = subprocess.run([sys.executable, "-c", kod, sciezka, wid, teksty[1], str(int(po_zapisie))],
                            capture_output=True, text=True, timeout=5)
    assert awaria.returncode == 51 + po_zapisie, awaria.stderr
    s.sil = s._silnik()
    assert bool(s.sil.db.wpis_po_kluczu(wid, "awaria-1")) == po_zapisie
    q = wyslij(s, wid, teksty[1], "awaria-1")
    assert (q == awaria.stdout.strip()) == po_zapisie
    r = wyslij(s, wid, teksty[2], "awaria-2")
    s.do_stanu(r, "gotowe")
    assert len(s.brama.runs(AGENT)) == 3
    sprawdz(s, wid, pid, q, r)


@pytest.mark.parametrize("po_post", [False, True])
def test_restart_wysylki_z_tym_samym_kluczem(swiat, teksty, po_post):
    s = swiat
    start = s.sil.brama.start
    granica = threading.Event()

    async def przerwij(*a, **kw):
        if po_post:
            await start(*a, **kw)
        granica.set()
        await asyncio.Event().wait()

    s.sil.brama.start = przerwij
    out = s.nowy("@teste2ea " + teksty[0])
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    assert granica.wait(5)
    p = s.p(pid)
    assert p["stan"] == "wysylanie" and p["cialo_sha"] and not p["run_id"]
    q = wyslij(s, wid, teksty[1], "dalej-1")
    s.restart()
    assert wyslij(s, wid, teksty[1], "dalej-1") == q
    s.do_stanu(q, "gotowe")
    assert s.p(pid)["stan"] == "gotowe"
    klucze = [r["naglowki"]["idempotency-key"] for r in s.brama.runs(AGENT)]
    assert klucze == [p["idem"]] * (1 + po_post) + [s.p(q)["idem"]]
    sprawdz(s, wid, pid, q)


def test_opoznione_ponowienie_po_otwarciu_bazy(swiat, teksty, monkeypatch):
    s = swiat
    monkeypatch.setattr(M.przebiegi, "PONOW_WEWN_S", 1.2)

    def przerwij(payload):
        raise RuntimeError("przygotowanie")

    s.sil.rejestr._wejscie = przerwij
    out = s.nowy("@teste2ea " + teksty[0])
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    termin = T.czekaj(lambda: s.p(pid)["nastepna_proba_at"], czas=3)
    start = s.brama._start
    czasy = []

    def zapisz(*a):
        czasy.append(time.time())
        return start(*a)

    s.brama._start = zapisz
    s.restart()
    q = wyslij(s, wid, teksty[2], "dalej-2")
    s.do_stanu(q, "gotowe")
    assert len(czasy) == 2 and czasy[0] >= termin
    sprawdz(s, wid, pid, q)


def test_po_awarii_nie_wysyla_samego_kontekstu_zamiast_utraconej_tresci(swiat):
    s = swiat
    out = s.nowy("@teste2ea początek")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    s.do_stanu(pid, "gotowe")
    s.sil.zamknij()
    db = M.rozmowy.Rozmowy(s.sil.sciezka_db)
    try:
        p = db.dodaj_przebieg(watek_id=wid, wpis_id=None, lancuch_id=pid, agent=AGENT, rola="rozmowa",
                              stan="wysylanie", zrodlo="wlasciciel", payload=None)
    finally:
        db.zamknij()
    s.sil = s._silnik()
    assert s.do_stanu(p["id"], "blad")["blad"]["kod"] == "brak_tresci"
    q = wyslij(s, wid, "dalej", "dalej-4")
    s.do_stanu(q, "gotowe")
    assert len(s.brama.runs(AGENT)) == 2


def test_odmowa_zapisu_przyjecia_nie_powtarza_post(swiat, monkeypatch):
    s = swiat
    zapis = s.sil.db.zmien_przebieg
    odmowy = []

    def z_usterka(pid, **kw):
        if kw.get("run_id") and not odmowy:
            odmowy.append(pid)
            raise sqlite3.OperationalError("database is locked")
        return zapis(pid, **kw)

    monkeypatch.setattr(M.przebiegi, "ODPYTANIE_S", 0.05)
    s.sil.db.zmien_przebieg = z_usterka
    out = s.nowy("@teste2ea raport")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    s.do_stanu(pid, "gotowe")
    assert odmowy == [pid] and len(s.brama.runs(AGENT)) == 1
    sprawdz(s, wid, pid)


def restart_bramy(s, p, *, odmawia=False, wynik="cancelled"):
    """Hermes po awarii zwraca pokolenie zgłoszenia i przyjmuje potwierdzenie tylko tego pokolenia."""
    brama = s.brama
    run = brama.przebiegi[p["run_id"]]
    run.status = "unknown"
    dane = {"admission_id": "adm_" + run.id, "execution_generation": 7}
    run.koniec = dane
    zadanie = brama._zadanie
    potwierdzenia = []

    async def obsluz(metoda, sciezka, agent, body, raw, headers):
        if metoda == "POST" and sciezka == f"/v1/runs/{run.id}/resolve-unknown":
            potwierdzenia.append((agent, body))
            if odmawia or agent != AGENT or body != dane or run.status != "unknown":
                return T.atrapa_bramy._blad(409, "unknown_execution")
            run.status = wynik
            run.koniec = {"output": "wynik" if wynik == "completed" else ""}
            for q in brama.przebiegi.values():
                if q.status == "queued" and q.sid == run.sid:
                    q.zwolnij.set()
            return 200, {"status": wynik}, {}
        if sciezka.endswith("/stop"):
            q = brama.przebiegi[sciezka.split("/")[-2]]
            if q.status == "queued":
                q.status = "cancelled"
                return 200, {"status": q.status}, {}
        return await zadanie(metoda, sciezka, agent, body, raw, headers)

    brama._zadanie = obsluz
    return potwierdzenia, dane


def test_unknown_przerywa_bez_powtorki_i_zwalnia_kolejke(swiat, teksty):
    s = swiat
    out = s.nowy("@teste2ea [czekaj] " + teksty[0])
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    p = s.do_stanu(pid, "przyjety")
    q = wyslij(s, wid, teksty[2], "dalej-3")
    s.sil.zamknij()
    potwierdzenia, dane = restart_bramy(s, p)
    s.sil = s._silnik()
    s.do_stanu(q, "gotowe")
    assert s.p(pid)["stan"] == "przerwane"
    blad = s.p(pid)["blad"]
    assert blad["kod"] == "przerwana_restartem"
    assert "przerwał" in blad["komunikat"] and "interrupted" in blad["komunikat_en"]
    assert potwierdzenia == [(AGENT, dane)] and len(s.brama.runs(AGENT)) == 2
    sprawdz(s, wid, pid, q)


def test_po_potwierdzeniu_bramy_liczy_sie_wynik_nie_sama_zgoda(swiat):
    s = swiat
    out = s.nowy("@teste2ea [czekaj] praca")
    pid = out["przebiegi"][0]["id"]
    p = s.do_stanu(pid, "przyjety")
    s.sil.zamknij()
    potwierdzenia, dane = restart_bramy(s, p, wynik="completed")
    s.sil = s._silnik()
    zakonczony = s.do_stanu(pid, "gotowe")
    assert s.sil.rejestr.widok(zakonczony)["tekst_dotad"] == "wynik"
    assert potwierdzenia == [(AGENT, dane)] and len(s.brama.runs(AGENT)) == 1


def test_przerwana_z_tym_samym_czasem_nie_blokuje_nastepnej(swiat, teksty):
    s = swiat
    out = s.nowy("@teste2ea [przerwij] " + teksty[0])
    p = s.do_stanu(out["przebiegi"][0]["id"], "przerwane")
    potwierdzenia, dane = restart_bramy(s, p)
    # Drugi identyfikator jest późniejszy w tym samym tyknięciu zegara.
    nastepna = {**p, "id": p["id"] + "1", "stan": "wysylanie", "run_id": None}
    wynik = asyncio.run_coroutine_threadsafe(s.sil.rejestr._odblokuj_wczesniejsze(nastepna), s.sil.loop)
    assert wynik.result(5) and potwierdzenia == [(AGENT, dane)]
    assert s.brama.przebiegi[p["run_id"]].status == "cancelled"


@pytest.mark.parametrize("odmawia", [False, True])
def test_unknown_execution_rozlicza_juz_przyjeta_wiadomosc(swiat, teksty, odmawia):
    s = swiat
    out = s.nowy("@teste2ea [przerwij] " + teksty[0])
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    p = s.do_stanu(pid, "przerwane")
    potwierdzenia, dane = restart_bramy(s, p, odmawia=odmawia)
    tura = s.brama._tura

    async def zablokuj(run):
        if s.brama.przebiegi[p["run_id"]].status == "unknown":
            run.kolejka.put_nowait({"event": "run.failed", "error": "unknown_execution"})
            await run.zwolnij.wait()
        await tura(run)

    s.brama._tura = zablokuj
    q = wyslij(s, wid, teksty[1], "po-blokadzie")
    s.do_stanu(q, "blad" if odmawia else "gotowe")
    assert potwierdzenia == [(AGENT, dane)]
    assert len(s.brama.runs(AGENT)) == 2
    if odmawia:
        blad = s.p(q)["blad"]
        assert "blokuje" in blad["komunikat"] and "blocking" in blad["komunikat_en"]
        assert s.brama.przebiegi[s.p(q)["run_id"]].status == "cancelled"
    else:
        r = wyslij(s, wid, teksty[2], "po-blokadzie-2")
        s.do_stanu(r, "gotowe")
    s.restart()
    assert [w["content"] for w in s.brama.wiersze(AGENT) if w["role"] == "user"] == [
        x["payload"]["tekst"] for x in s.sil.db.przebiegi_watku(wid) if x["stan"] != "blad"]


@pytest.mark.parametrize("dostarczono", [False, True])
def test_te_same_slowa_na_granicy_tury_po_restarcie(swiat, teksty, dostarczono):
    s = swiat
    out = s.nowy("@teste2ea [wolno:1] " + teksty[0])
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    p = s.do_stanu(pid, "pracuje")
    a = wyslij(s, wid, teksty[1], "dopisek-1", tryb_kolejki="dopisz")
    run = s.brama.przebiegi[p["run_id"]]
    run.koncowka = not dostarczono
    b = wyslij(s, wid, teksty[1], "dopisek-2", tryb_kolejki="dopisz")
    run.oczekujace.clear()  # ginie tylko bufor bramy, nie historia
    q = wyslij(s, wid, teksty[2], "po-dopisku")
    s.sil.zamknij()
    (s.home / "gateway.pid").touch()
    s.sil = s._silnik()
    s.do_stanu(q, "gotowe")
    assert s.p(a)["stan"] == "wlaczony"
    assert s.p(b)["stan"] == ("wlaczony" if dostarczono else "gotowe")
    steery = [w["content"] for w in s.brama.wiersze(AGENT) if w["display_kind"] == "steer"]
    assert sum(a in t for t in steery) == 1 and sum(b in t for t in steery) == int(dostarczono)
    sprawdz(s, wid, pid, a, b, q)


@pytest.mark.parametrize("los", ["odmowa", "wycofany", "weszla"])
def test_bramka_dopisku_na_granicy_tury(swiat, teksty, monkeypatch, los):
    s = swiat
    out = s.nowy("@teste2ea [wolno:0.6] " + teksty[0])
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    s.do_stanu(pid, "pracuje")
    wtyczka = T.load_script("sesje/plugin/dopiski.py")
    bufor = [SimpleNamespace(text="inna wiadomość")]
    agent = SimpleNamespace(_pending_steer_lock=threading.Lock(), czesci=bufor)
    monkeypatch.setattr(wtyczka, "_agenci", lambda _: [agent])
    monkeypatch.setitem(sys.modules, "agent.interrupt_control", SimpleNamespace(
        _steer_parts=lambda a: a.czesci, _set_steer_parts=lambda a, nowe: setattr(a, "czesci", nowe)))
    runner = SimpleNamespace(adapters={}, session_authority=SimpleNamespace(), _sessions_map=lambda: {})
    wyslane = []

    async def dopisz(profil, run_id, tekst):
        wyslane.append(tekst)
        if los == "wycofany":
            bufor.append(SimpleNamespace(text=tekst))
        if los == "weszla":
            agent._steer_last_drain = (tekst, None)
        return {"accepted": los != "odmowa"}

    async def odbierz(znak):
        return wtyczka.odbierz(runner, SimpleNamespace(), znak)

    s.sil.brama.dopisz = dopisz
    s.sil.brama.odbierz_dopisek = odbierz
    q = wyslij(s, wid, teksty[1], "ostatni", tryb_kolejki="dopisz")
    s.do_stanu(q, "wlaczony" if los == "weszla" else "gotowe")
    assert len(wyslane) == 1 and q in wyslane[0]
    assert [c.text for c in agent.czesci] == ["inna wiadomość"]
    assert len(s.brama.runs(AGENT)) == (1 if los == "weszla" else 2)
    sprawdz(s, wid, pid, q)


def test_brak_historii_po_awarii_nie_jest_dowodem_niedoreczenia(swiat, monkeypatch):
    s = swiat
    out = s.nowy("@teste2ea [wolno:0.6] plan")
    wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
    s.do_stanu(pid, "pracuje")
    q = wyslij(s, wid, "Uzupełnij", "dopisek-3", tryb_kolejki="dopisz")
    monkeypatch.setattr(s.sil.czytnik, "steery_po", lambda *a: None)
    (s.home / "gateway.pid").touch()
    s.do_stanu(pid, "gotowe")
    assert s.do_stanu(q, "kolejka")["powod"] == "wstrzymane"
    r = wyslij(s, wid, "Następna", "po-braku-historii")
    s.do_stanu(r, "gotowe")
    assert len(s.brama.runs(AGENT)) == 2
