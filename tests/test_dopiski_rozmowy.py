"""Dopiski do trwającej pracy, awarie bramy i pliki z czatu: co widzi właściciel i ile razy praca naprawdę rusza.
Świat z tests/test_silnik_rozmow.py, a przy zabiciu bramy osobny proces na prawdziwym porcie (tests/brama_proces.py)."""
from __future__ import annotations

import asyncio
import json
import os
import socket
import sqlite3
import subprocess
import sys
import time
import urllib.request
from pathlib import Path

import pytest

import test_silnik_rozmow as T
from conftest import load_script

M, P, czekaj = T.M, T.P, T.czekaj
AGENT = "test-e2e-a"
CZ, BR = M.czytnik, M.brama


@pytest.fixture
def swiat(tmp_path):
    s = T.Swiat(tmp_path)
    yield s
    s.zamknij()


def praca(s, tekst="[wolno:1.5] zrób raport"):
    out = s.nowy("@teste2ea " + tekst)
    pid = out["przebiegi"][0]["id"]
    return out["watek"]["id"], pid, s.do_stanu(pid, "pracuje")


def dopisz(s, wid, tekst, klucz):
    r = s.wyslij(wid, "@teste2ea " + tekst, klucz=klucz, tryb_kolejki="dopisz")
    assert r.status_code == 202, r.text
    return r.json()["przebiegi"][0]["id"]


def na_silniku(s, coro):
    return asyncio.run_coroutine_threadsafe(coro, s.sil.loop).result(10)


# ----------------------------------------------------------------------------------------------- przypomnienie zlecenia

@pytest.mark.parametrize("en", [None, "English", "en_US", "en_GB"])
def test_dopisek_niesie_zlecenie_a_rozmowa_go_nie_pokazuje(swiat, en):
    s = swiat
    if en:
        plik = s.jarvo / "knowledge" / "user" / "USER.md"
        plik.parent.mkdir(parents=True)
        plik.write_text(f"# Owner\n- Language: {en}\n", encoding="utf-8")
    wid, pid, p = praca(s, "[wolno:1.5] zrób raport\nze sprzedaży")
    q = dopisz(s, wid, "gdzie jest plik?", "d-1")
    s.do_stanu(q, "wlaczony")
    poszlo, = s.brama.przebiegi[p["run_id"]].dopisane
    assert ("keep working on the earlier task" if en else "pracuj dalej nad wcześniejszym zleceniem") in poszlo
    assert "zrób raport ze sprzedaży" in poszlo and poszlo.startswith("gdzie jest plik?\n")
    pozycje = s.k.get(f"{P}/rozmowy/{wid}/os").json()["pozycje"]
    assert sum(x["rodzaj"] == "wlasciciel" and "gdzie jest plik?" in x["tekst"] for x in pozycje) == 1
    # odpowiedź atrapy powtarza to, co dostała; obcych pozycji z dopiskiem nie ma
    assert not [x for x in pozycje if x["rodzaj"] in ("obca", "dopisano")]


def test_dwa_sklejone_dopiski_i_stary_wiersz_czytaja_sie_bez_linii_panelu():
    a, b = ("[Panel: dopisek p_%s]" % (c * 21) for c in "ab")
    razem = "\n".join(f"{CZ.z_przypomnieniem(t, 'x' * 900, en)}\n{z}" for t, en, z in
                      (("pierwszy", False, a), ("drugi\n\n[Panel: moje]", True, b)))
    assert CZ.tekst_steera(razem) == "pierwszy\ndrugi\n\n[Panel: moje]"
    assert CZ.dopisek_w_steerze(razem, "pierwszy") and not CZ.dopisek_w_steerze(razem, "x")
    assert max(map(len, razem.split("\n"))) < 700
    assert CZ.z_przypomnieniem("sam dopisek", " \n") == "sam dopisek"


# ----------------------------------------------------------------------------------------------- los dopisku

def odbior(s, odpowiedz):
    """Wtyczka bramy odpowiada na pytanie o dopisek; `odpowiedz` = los albo wyjątek."""
    pytania = []

    async def odbierz(znak):
        pytania.append(znak)
        wynik = odpowiedz(len(pytania)) if callable(odpowiedz) else odpowiedz
        if isinstance(wynik, Exception):
            raise wynik
        return wynik

    s.sil.brama.odbierz_dopisek = odbierz
    return pytania


@pytest.mark.parametrize("zwrot", [True, False], ids=["pokwitowanie", "przepadl"])
def test_dopisek_z_ostatniego_zdania_rusza_sam_i_raz(swiat, zwrot):
    """Brama oddała go na pokwitowaniu tury albo zgubiła, a w buforze już go nie ma (`brak`)."""
    s = swiat
    odbior(s, "brak")
    wid, pid, p = praca(s, "[wolno:0.6] plan")
    run = s.brama.przebiegi[p["run_id"]]
    run.koncowka = True
    q = dopisz(s, wid, "dodaj koszty", "d-1")
    if not zwrot:
        run.oczekujace.clear()
    s.do_stanu(q, "gotowe")
    tury = [str(z["cialo"]["input"]) for z in s.brama.runs(AGENT)]
    assert len(tury) == 2 and tury[1].endswith("dodaj koszty") and "[Panel:" not in tury[1]


def test_blad_bramy_oddaje_dopisek_wlascicielowi(swiat):
    s = swiat
    pytania = odbior(s, BR.BladBramy("odrzucone", status=500))
    wid, pid, p = praca(s, "[wolno:0.6] plan")
    s.brama.przebiegi[p["run_id"]].koncowka = True
    q = dopisz(s, wid, "dodaj koszty", "d-1")
    s.do_stanu(pid, "gotowe")
    assert s.do_stanu(q, "kolejka")["powod"] == "wstrzymane"
    assert len(pytania) == M.przebiegi.PROB_ODBIORU and len(s.brama.runs(AGENT)) == 1
    # następna rozmowa z agentem nie czeka, a wstrzymaną wysyła właściciel: raz
    r = s.wyslij(wid, "@teste2ea następna").json()["przebiegi"][0]["id"]
    s.do_stanu(r, "gotowe")
    assert s.k.post(f"{P}/przebiegi/{q}/wyslij-teraz").status_code in (200, 202)
    s.do_stanu(q, "gotowe")
    assert len(s.brama.runs(AGENT)) == 3


@pytest.mark.parametrize("dotarlo", [True, False], ids=["read-timeout", "connect-error"])
def test_niedostepnosc_bramy_nie_blokuje_dopisku_bez_konca(swiat, monkeypatch, dotarlo):
    s = swiat
    monkeypatch.setattr(M.przebiegi, "CZAS_ODBIORU_S", 0.1, raising=False)
    pytania = odbior(s, BR.BladBramy("niedostepna", dotarlo=dotarlo))
    wid, pid, p = praca(s, "[wolno:0.6] plan")
    s.brama.przebiegi[p["run_id"]].koncowka = True
    q = dopisz(s, wid, "dodaj koszty", "d-1")
    s.do_stanu(pid, "gotowe")
    assert s.do_stanu(q, "kolejka", czas=5)["powod"] == "wstrzymane"
    assert len(pytania) >= 2 and len(s.brama.runs(AGENT)) == 1
    r = s.wyslij(wid, "@teste2ea następna").json()["przebiegi"][0]["id"]
    s.do_stanu(r, "gotowe")
    assert s.p(q)["powod"] == "wstrzymane" and len(s.brama.runs(AGENT)) == 2


def test_slad_wczesniejszej_proby_nie_kwituje_ponownego_dopisku(swiat, monkeypatch):
    s = swiat
    monkeypatch.setattr(M.przebiegi, "PROB_ODBIORU", 1)
    znaki = odbior(s, BR.BladBramy("odrzucone", status=500))
    wid, _, p = praca(s, "[wolno:0.6] plan")
    s.brama.przebiegi[p["run_id"]].koncowka = True
    q = dopisz(s, wid, "dodaj koszt", "d-1")
    assert s.do_stanu(q, "kolejka")["powod"] == "wstrzymane"
    # Po odzyskaniu historii jedynym śladem jest pierwsza próba. Druga tura nie zdążyła go odczytać.
    monkeypatch.setattr(s.sil.czytnik, "steery_po", lambda *_: [znaki[0]])
    odbior(s, "brak")
    r = s.wyslij(wid, "@teste2ea [wolno:1] nowy plan").json()["przebiegi"][0]["id"]
    s.brama.przebiegi[s.do_stanu(r, "pracuje")["run_id"]].koncowka = True
    assert s.k.post(f"{P}/przebiegi/{q}/dopisz", json={"klucz": "ponow-1"}).is_success
    s.do_stanu(q, "gotowe", czas=7)
    assert len(s.brama.runs(AGENT)) == 3 and s.brama.runs(AGENT)[-1]["cialo"]["input"].endswith("dodaj koszt")


def test_chwilowy_blad_bramy_nie_wstrzymuje_dopisku(swiat):
    s = swiat
    odbior(s, lambda n: BR.BladBramy("odrzucone", status=500) if n < 3 else "wycofany")
    wid, pid, p = praca(s, "[wolno:0.6] plan")
    s.brama.przebiegi[p["run_id"]].koncowka = True
    q = dopisz(s, wid, "dodaj koszty", "d-1")
    s.do_stanu(q, "gotowe")
    assert len(s.brama.runs(AGENT)) == 2


def test_dopisek_czeka_na_powrot_bramy(swiat, monkeypatch):
    """Gdy bramy nie ma, nikt dopisku nie wykona. Nowa brama = stary bufor zginął, więc idzie jako osobna tura."""
    s = swiat
    monkeypatch.setattr(M.przebiegi, "PROB_ODBIORU", 1)
    pytania = odbior(s, BR.BladBramy("niedostepna"))
    wid, pid, p = praca(s, "[wolno:0.6] plan")
    s.brama.przebiegi[p["run_id"]].koncowka = True
    q = dopisz(s, wid, "dodaj koszty", "d-1")
    s.do_stanu(pid, "gotowe")
    czekaj(lambda: len(pytania) >= 3, 8, "kolejne pytania o dopisek")
    assert s.p(q)["stan"] == "dopisany"
    s.brama.przebiegi[p["run_id"]].oczekujace.clear()
    (s.home / "gateway.pid").touch()
    s.do_stanu(q, "gotowe")
    assert len(s.brama.runs(AGENT)) == 2


@pytest.mark.parametrize("w_turze", [True, False])
def test_dopisek_w_trybie_lekkim_wykonuje_sie_raz(tmp_path, monkeypatch, w_turze):
    """Tura lekka ma własny profil i własny state.db: tam trzeba szukać śladu dopisku."""
    monkeypatch.setattr(M.przebiegi.Rejestr, "_dokoncz_zapowiedz", lambda *a: False)
    s = T.Swiat(tmp_path)
    try:
        klucz = "k" * 16
        kat = s.home / "profiles" / "jarvo-lekki"
        kat.mkdir()
        (kat / ".env").write_text(f"API_SERVER_KEY={klucz}\n", encoding="utf-8")
        T.atrapa_bramy.baza_profilu(kat / "state.db")
        s.brama.klucze["jarvo-lekki"] = klucz
        s.sil.rejestr.wybierz_tryb = lambda *a: {"tryb": "lekki", "powod": "Tryb lekki", "powod_en": "Light mode"}
        odbior(s, "brak")
        out = s.nowy("[wolno:0.8] plan")
        wid, pid = out["watek"]["id"], out["przebiegi"][0]["id"]
        p = s.do_stanu(pid, "pracuje")
        assert p["payload"]["tryb"] == "lekki"
        s.brama.przebiegi[p["run_id"]].koncowka = not w_turze
        q = s.wyslij(wid, "dodaj koszty", klucz="d-1", tryb_kolejki="dopisz").json()["przebiegi"][0]["id"]
        s.do_stanu(q, "wlaczony" if w_turze else "gotowe")
        time.sleep(1.2)                                     # spóźniona kontrola nie może wysłać go drugi raz
        assert len(s.brama.runs("jarvo-lekki")) == (1 if w_turze else 2) and not s.brama.runs("jarvo")
        wiersze = [w["content"] for w in s.brama.wiersze("jarvo-lekki") if w["role"] == "user"]
        assert sum("dodaj koszty" in w for w in wiersze) == 1
        pozycje = s.k.get(f"{P}/rozmowy/{wid}/os").json()["pozycje"]
        assert sum("dodaj koszty" in x["tekst"] for x in pozycje if x["rodzaj"] in ("wlasciciel", "obca", "dopisano")) == 1
    finally:
        s.zamknij()


def test_nowsza_wiadomosc_nie_wyprzedza_starszej(tmp_path):
    """Pierwszy dopisek jest jeszcze w drodze do bramy; drugi czeka na niego, a potem też wchodzi do tej tury."""
    s = T.Swiat(tmp_path, auto_dopisek=True)
    try:
        wid, pid, p = praca(s, "[wolno:3] plan")
        oryginal, weszly = s.sil.brama.dopisz, []

        async def wolno(profil, run_id, tekst):
            if "pierwszy" in tekst:
                await asyncio.sleep(0.6)
            weszly.append(tekst.split("\n")[0])
            return await oryginal(profil, run_id, tekst)

        s.sil.brama.dopisz = wolno
        from concurrent.futures import ThreadPoolExecutor
        with ThreadPoolExecutor(2) as pula:
            a = pula.submit(dopisz, s, wid, "pierwszy", "d-1")
            czekaj(lambda: any(q["stan"] == "dopisany" for q in s.sil.db.przebiegi_watku(wid)), 3)
            b = pula.submit(dopisz, s, wid, "drugi", "d-2")
            a, b = a.result(), b.result()
        s.do_stanu(a, "wlaczony")
        s.do_stanu(b, "wlaczony")
        assert weszly == ["pierwszy", "drugi"] and len(s.brama.runs(AGENT)) == 1
    finally:
        s.zamknij()


@pytest.mark.parametrize("przed", [True, False])
def test_tylko_tura_sprzed_wyslania_znaczy_konczy_poprzednie(swiat, monkeypatch, przed):
    """Dzierżawa wzięta po wysłaniu to już ta tura (Hermes np. opisuje zdjęcia, zanim zapisze wiadomość)."""
    s, rej = swiat, swiat.sil.rejestr
    wid = s.k.post(f"{P}/rozmowy", json={"tytul": "Zdjęcia"}).json()["watek"]["id"]
    wyslano = rej.zegar() - 10
    monkeypatch.setattr(s.sil.czytnik, "dzierzawa",
                        lambda *a: {"sesja_id": "s_x", "platforma": "api_server", "od": wyslano + (-5 if przed else 1)})

    async def stan(*a):
        return {"status": "running"}

    monkeypatch.setattr(s.sil.brama, "stan", stan)

    async def sprawdz():
        p = rej.zlec(watek_id=wid, wpis_id=None, agent="jarvo", prosba="co tu jest?", lancuch_id="l")
        p = rej._przejdz(p, "wysylanie", sesja_id="s_x", wyslany_at=wyslano, payload_sha="abc")
        p = rej._przejdz(p, "przyjety", run_id="run_x", przyjety_at=wyslano)
        await rej.kontrola()
        p = rej.db.przebieg(p["id"])
        rej._koniec(p, "zatrzymane")
        return p["stan"]

    assert na_silniku(s, sprawdz()) == ("czeka_na_ture" if przed else "przyjety")


# ----------------------------------------------------------------------------------------------- wklejki

@pytest.fixture
def z_wklejkami(monkeypatch):
    w = load_script("hq/plugin/wklejki.py", "jarvo_test_sr_wklejki")
    monkeypatch.setattr(w, "_PAMIEC", w.Pamiec())
    monkeypatch.setattr(M, "wklejki", w, raising=False)
    return w


@pytest.mark.parametrize("en", [False, True])
def test_wklejona_odpowiedz_idzie_do_agenta_jako_cytat(z_wklejkami, swiat, en):
    """Wysyłka, dopisek Enterem i trasa dopisku: agent widzi, co jest cytatem, a wpis trzyma same słowa właściciela."""
    s = swiat
    if en:
        plik = s.jarvo / "knowledge" / "user" / "USER.md"
        plik.parent.mkdir(parents=True)
        plik.write_text("- Language: English\n", encoding="utf-8")
    dawna = "Proponuję wysłać ofertę do trzech piekarni w Krakowie we wtorek rano."
    z_wklejkami._PAMIEC.zbior = z_wklejkami.Zbior([z_wklejkami.Zrodlo("Web", time.time() - 60, dawna)])
    tekst = dawna + "\n\nzmień na środę"
    podpis = "The owner added:\nzmień na środę" if en else "Właściciel dopisał:\nzmień na środę"
    wid, pid, p = praca(s, "[wolno:3] plan")
    a = dopisz(s, wid, tekst, "w-1")
    r = s.k.post(f"{P}/przebiegi/{pid}/dopisz", json={"tekst": tekst, "klucz": "w-2"})
    assert r.status_code == 200, r.text
    b = r.json()["przebieg"]["id"]
    for x in (a, b):
        s.do_stanu(x, "wlaczony")
        w = s.sil.db.wpis(s.p(x)["wpis_id"])
        assert w["dane"]["wlasne"].endswith("zmień na środę") and w["dane"]["cytaty"][0]["kto"] == "Web"
        assert "piekarni" not in w["dane"]["wlasne"]
        assert w["dane"]["dopisane_do"] == pid and w["tekst"].endswith(tekst)
    poszly = s.brama.przebiegi[p["run_id"]].dopisane
    assert len(poszly) == 2 and all(podpis in t and "\n> Proponuję" in t for t in poszly)
    pozycje = s.k.get(f"{P}/rozmowy/{wid}/os").json()["pozycje"]
    assert not [x for x in pozycje if x["rodzaj"] in ("obca", "dopisano")]
    out = s.nowy("@teste2ea " + tekst)
    s.do_stanu(out["przebiegi"][0]["id"], "gotowe")
    assert podpis in str(s.brama.runs(AGENT)[-1]["cialo"]["input"])
    assert out["watek"]["tytul"] == "zmień na środę"


@pytest.mark.parametrize("wstep", [" \t@teste2ea:  ", "\n  "])
@pytest.mark.parametrize("en", [False, True])
def test_wklejka_z_odstepami_i_poleceniem(z_wklejkami, swiat, en, wstep):
    s, wk = swiat, z_wklejkami
    if en:
        plik = s.jarvo / "knowledge" / "user" / "USER.md"
        plik.parent.mkdir(parents=True)
        plik.write_text("- Language: English\n", encoding="utf-8")
    cytat = "The new bakery page is ready for publication tomorrow." if en else "Nowa strona piekarni jest gotowa do publikacji jutro."
    moje = "Wait until Friday!" if en else "Poczekaj do piątku!"
    wk._PAMIEC.zbior = wk.Zbior([wk.Zrodlo("Web", time.time() - 60, cytat)])
    przed = wstep + "Plan \U00010400\n"
    tekst = przed + cytat + "\n" + moje + " \t"
    out = s.nowy(tekst)
    p = s.do_stanu(out["przebiegi"][0]["id"], "gotowe")
    wpis = s.sil.db.wpis(p["wpis_id"])
    dane = wpis["dane"]
    assert wpis["tekst"] == tekst
    assert dane["wlasne"] == przed.strip() + "\n" + moje
    c, = dane["cytaty"]
    assert (c["od"], c["do"], c["kto"]) == (len(przed) + 1, len(przed) + 1 + len(cytat), "Web")
    wyslane = str(s.brama.przebiegi[p["run_id"]].cialo["input"])
    assert "\n> " + cytat + "\n" in wyslane
    assert ("The owner added:\n" if en else "Właściciel dopisał:\n") + moje in wyslane


@pytest.mark.parametrize("wzor", ["xxx ", "y", "2026-12-28 12:00:01 ERROR polaczenie zerwane\n"], ids=["spacje", "slowo", "log"])
@pytest.mark.parametrize("ile", [20_000, 50_000, 100_000])
def test_powtorzony_log_nie_zatrzymuje_wysylki_w_innej_rozmowie(z_wklejkami, swiat, monkeypatch, ile, wzor):
    """Ten sam długi, powtarzalny tekst drugi raz: krótka wiadomość gdzie indziej jest przyjęta w pół sekundy."""
    from concurrent.futures import ThreadPoolExecutor
    from threading import Event
    s, porownane, oryginal = swiat, [], z_wklejkami.rozpoznaj_w
    start = Event()

    def licz(tekst, zbior, nazwy):
        porownane.append((len(tekst), len(zbior.zrodla)))
        start.set()
        return oryginal(tekst, zbior, nazwy)

    monkeypatch.setattr(z_wklejkami, "rozpoznaj_w", licz)
    inna = s.k.post(f"{P}/rozmowy", json={"tytul": "Inna"}).json()["watek"]["id"]
    log = (wzor * (ile // len(wzor) + 1))[:ile - 1] + "q"
    zrodlo = s.k.post(f"{P}/rozmowy", json={"tytul": "Raport"}).json()["watek"]["id"]
    s.sil.db.dodaj_wpis(zrodlo, rodzaj="system", tekst=log, tresc=log)       # agent napisał to pierwszy
    s.do_stanu(s.nowy("@teste2ea " + log)["przebiegi"][0]["id"], "gotowe")

    start.clear()
    porownane.clear()
    with ThreadPoolExecutor(1) as pula:
        od = time.monotonic()
        dluga = pula.submit(s.nowy, "@teste2ea " + log)
        assert start.wait(5), "nie rozpoczęto rozpoznawania powtórzonego tekstu"
        czasy = []
        while not czasy or (not dluga.done() and len(czasy) < 5):
            t = time.monotonic()
            r = s.k.post(f"{P}/rozmowy/{inna}/wiadomosci",
                         json={"tekst": "@teste2eb krótka", "klucz": f"k-{len(czasy)}"})
            assert r.status_code == 202, r.text
            czasy.append(time.monotonic() - t)
            if not dluga.done():
                time.sleep(0.05)
        dluga.result()
    assert any(n >= ile - 1 and z >= 2 for n, z in porownane), porownane
    assert sum(n >= ile - 1 for n, _ in porownane) == 1, porownane
    assert max(czasy) < 0.5 and time.monotonic() - od < 5, czasy

# ----------------------------------------------------------------------------------------------- nietypowe błędy bramy

@pytest.mark.parametrize("blad", [["x", 1], {"message": {"a": 1}}, {"kod": 5}, 7, "zwykły"], ids=str)
def test_kazdy_blad_tury_konczy_sie_zdaniem(swiat, blad):
    s = swiat
    s.brama._koniec_oryg = s.brama._koniec

    def koniec(p, status, **pola):
        s.brama._koniec_oryg(p, "failed", error=blad, turn_exit_reason=blad)

    s.brama._koniec = koniec
    pid = s.nowy("@teste2ea hej")["przebiegi"][0]["id"]
    b = s.do_stanu(pid, "blad")["blad"]
    assert b["komunikat"] and isinstance(b["szczegoly"], str)


def test_nieczytelny_wynik_tury_nie_zostawia_pracy_w_toku(swiat, monkeypatch):
    s = swiat
    monkeypatch.setattr(M.przebiegi, "_wykonawca", lambda _: 1 / 0)
    pid = s.nowy("@teste2ea hej")["przebiegi"][0]["id"]
    b = s.do_stanu(pid, "blad")["blad"]
    assert b["kod"] == "odpowiedz_bramy" and "brama" in b["komunikat"] and "gateway" in b["komunikat_en"]


@pytest.mark.parametrize("tresc", [b"ok", b"[1]", b"{}"])
def test_zgoda_bez_numeru_pracy_nie_uruchamia_jej_drugi_raz(swiat, tresc):
    """Brama przyjęła pracę, ale odpowiedź przyszła uszkodzona: to samo pytanie tym samym kluczem oddaje numer."""
    s, oryginal, razy = swiat, swiat.brama.obsluz, []

    async def uszkodz(request):
        odp = await oryginal(request)
        if request.method == "POST" and request.url.path.endswith("/v1/runs"):
            razy.append(1)
            if len(razy) == 1:
                return T.httpx.Response(202, content=tresc)
        return odp

    s.sil.brama.http._transport.handler = uszkodz
    pid = s.nowy("@teste2ea hej")["przebiegi"][0]["id"]
    s.do_stanu(pid, "gotowe")
    assert len(razy) == 2 and len(s.brama.przebiegi) == 1


def test_brama_ktora_stale_oddaje_500_nie_trzyma_rozmowy(swiat, monkeypatch):
    s = swiat
    pid = s.nowy("@teste2ea [czekaj] plan")["przebiegi"][0]["id"]
    s.do_stanu(pid, "przyjety")
    rej, zegar = s.sil.rejestr, s.sil.rejestr.zegar

    async def stan(*a):
        raise BR.BladBramy("odrzucone", "boom", status=500)

    monkeypatch.setattr(s.sil.brama, "stan", stan)
    try:
        for minuty in (2, 9, 13):
            rej.zegar = lambda m=minuty: time.time() + m * 60
            na_silniku(s, rej.straznik())
    finally:
        rej.zegar = zegar
    assert s.p(pid)["stan"] == "zgubione"


# ----------------------------------------------------------------------------------------------- port i zabita brama

def wolny_port():
    with socket.socket() as g:
        g.bind(("127.0.0.1", 0))
        return g.getsockname()[1]


class SwiatProcesu(T.Swiat):
    """Panel łączy się z bramą po HTTP na porcie z `<dane>/.env`, bez podmiany transportu."""

    def _silnik(self):
        if not (self.home / ".env").exists():
            self.port = wolny_port()
            (self.home / ".env").write_text(f"API_SERVER_KEY={'d' * 16}\nAPI_SERVER_PORT={self.port}\n", encoding="utf-8")
            self.proces = self.uruchom_brame()
        s = M.silnik.Silnik(moduly=M, home=self.home, jarvo_dir=self.jarvo, api_base=BR.adres_api(self.home),
                            agenci=self.agenci, hub=self.hub, log=self.logi.append, limit=self.limit,
                            odstep_odpytania=0.2)
        s.start(czekaj=10)
        assert s.dziala(), s.blad
        return s

    def uruchom_brame(self):
        proces = subprocess.Popen([sys.executable, str(Path(__file__).with_name("brama_proces.py")), str(self.home)])

        def odpowiada():
            assert proces.poll() is None, "proces bramy nie wstał"
            try:
                return urllib.request.urlopen(f"http://127.0.0.1:{self.port}/health", timeout=1).status == 200
            except OSError:
                return False

        czekaj(odpowiada, 15, "brama odpowiada")
        return proces

    def zamknij(self):
        super().zamknij()
        self.proces.kill()
        self.proces.wait(5)

    def przyjecia(self):
        linie = (self.home / "przyjecia.jsonl").read_text(encoding="utf-8").splitlines()
        return [w for w in map(json.loads, linie) if w["co"] == "start"]


@pytest.fixture
def swiat_procesu(tmp_path, monkeypatch):
    for k in ("JARVO_HQ_API_BASE", "API_SERVER_PORT"):
        monkeypatch.delenv(k, raising=False)
    monkeypatch.setattr(M.przebiegi.Rejestr, "auto_dopisek", False)
    s = SwiatProcesu(tmp_path)
    yield s
    s.zamknij()


@pytest.mark.parametrize("restart_panelu", [False, True])
def test_zabita_brama_zwalnia_rozmowe_i_dopisek_po_powrocie(swiat_procesu, restart_panelu):
    """SIGKILL w środku tury: jej dzierżawa jest ważna jeszcze 5 minut, a bufor dopisku ginie. Po powrocie bramy
    praca kończy się komunikatem, dopisek i następna wiadomość ruszają same, każda raz."""
    s = swiat_procesu
    wid, pid, p = praca(s, "[wolno:30] zrób raport")
    q = dopisz(s, wid, "[bufor] dodaj koszty", "d-1")
    assert s.p(q)["stan"] == "dopisany"
    r = s.wyslij(wid, "@teste2ea co dalej?", klucz="n-1").json()["przebiegi"][0]["id"]
    s.proces.kill()
    s.proces.wait(5)
    if restart_panelu:
        s.restart()
    baza = s.home / "profiles" / AGENT / "state.db"
    with sqlite3.connect(baza) as c:
        (trzyma, do), = c.execute("SELECT holder, expires_at FROM session_turn_leases")
    assert f"pid={s.proces.pid}:" in trzyma and do - time.time() > 200
    s.proces = s.uruchom_brame()
    od = time.monotonic()
    for x in (q, r):
        s.do_stanu(x, "gotowe", czas=25)
    assert time.monotonic() - od < 25
    b = s.p(pid)
    assert b["stan"] == "przerwane" and b["blad"]["kod"] == "przerwana_restartem"
    assert "Nie powtarzam" in b["blad"]["komunikat"] and "not run again" in b["blad"]["komunikat_en"]
    assert [w["klucz"] for w in s.przyjecia()] == [s.p(x)["idem"] for x in (pid, q, r)]
    with sqlite3.connect(baza) as c:
        wiersze = [t for t, in c.execute("SELECT content FROM messages WHERE role = 'user' ORDER BY id")]
    assert [sum(z in w for w in wiersze) for z in ("zrób raport", "dodaj koszty", "co dalej?")] == [1, 1, 1]


@pytest.mark.parametrize("linia", ["API_SERVER_PORT=8645 # port", "export API_SERVER_PORT='8645'  # port"])
def test_numer_portu_z_komentarzem(tmp_path, linia):
    plik = tmp_path / "ustawienia-testowe.txt"
    plik.write_text(linia, encoding="utf-8")
    assert BR._czytaj_env(plik)["API_SERVER_PORT"] == "8645"


def test_panel_pyta_brame_na_porcie_z_instalacji(swiat_procesu, monkeypatch, tmp_path):
    s = swiat_procesu
    assert s.sil.api_base == f"http://127.0.0.1:{s.port}" and s.port != 8642
    monkeypatch.setenv("HERMES_HOME", str(s.home))
    monkeypatch.setenv("JARVO_HQ_SILNIK", "0")
    monkeypatch.setenv("JARVO_PREVIEW_PORT", "0")
    monkeypatch.setenv("JARVO_SHARE_KEYS", "0")
    panel = load_script("hq/plugin/plugin_api.py", f"jarvo_test_port_{tmp_path.name}")
    assert panel.API_BASE == f"http://127.0.0.1:{s.port}"
    pid = s.nowy("@teste2ea hej")["przebiegi"][0]["id"]
    s.do_stanu(pid, "gotowe")
    # otoczenie procesu z innej instalacji nie wygrywa z portem tej instalacji
    monkeypatch.setenv("API_SERVER_PORT", "8642")
    assert BR.adres_api(s.home).endswith(f":{s.port}")
    monkeypatch.setenv("API_SERVER_PORT", "9001")
    assert BR.adres_api(tmp_path / "brak").endswith(":9001")
    (tmp_path / ".env").write_text("API_SERVER_PORT=zły\n", encoding="utf-8")
    monkeypatch.delenv("API_SERVER_PORT")
    assert BR.adres_api(tmp_path).endswith(":8642")


def test_dzierzawa_liczy_sie_tylko_z_zywym_procesem_tej_przestrzeni(tmp_path):
    baza = T.atrapa_bramy.baza_profilu(tmp_path / "state.db")
    proces = subprocess.Popen([sys.executable, "-I", "-c", "import time; time.sleep(30)"])
    ns = os.readlink("/proc/self/ns/pid").strip("pid:[]") if sys.platform.startswith("linux") else ""

    def trzyma(holder):
        with sqlite3.connect(baza) as c:
            c.execute("INSERT OR REPLACE INTO session_turn_leases VALUES ('s1', ?, ?, ?)",
                      (holder, time.time(), time.time() + 300))
        return bool(CZ.dzierzawy(baza, ["s1"], time.time()))

    nasz = f"pid={proces.pid}:" + (f"pidns={ns}:" if ns else "") + "turn=x"
    try:
        assert trzyma(nasz)
    finally:
        proces.kill()
        proces.wait()
    assert not trzyma(nasz)
    if ns:
        assert trzyma(f"pid={proces.pid}:pidns={int(ns) + 1}:turn=x")
    assert trzyma("bez numeru")      # wątpliwość = tura trwa


# ----------------------------------------------------------------------------------------------- pliki, status, stary czat

@pytest.fixture
def api(tmp_path, monkeypatch):
    for k, v in (("HERMES_HOME", str(tmp_path)), ("JARVO_PREVIEW_PORT", "0"), ("JARVO_SHARE_KEYS", "0"),
                 ("JARVO_HQ_SILNIK", "0")):
        monkeypatch.setenv(k, v)
    a = load_script("hq/plugin/plugin_api.py", f"jarvo_test_dopiski_api_{tmp_path.name}")
    app = T.FastAPI()
    app.include_router(a.router, prefix=P)
    a.klient = T.TestClient(app, headers={"X-Jarvo-Request": "1"})
    a.skrzynka = lambda: sorted(p.name for p in (a.core.JARVO_DIR / "inbox").rglob("*") if p.is_file())
    return a


def wgraj(a, tresc=b"tresc"):
    return a.klient.post(f"{P}/upload", content=tresc, headers={"X-File-Name": "raport.pdf"})


def test_nieudane_wyslanie_nie_zostawia_pliku_i_mowi_w_obu_jezykach(api, monkeypatch):
    sprawdzone = {}
    sprawdzone["pusty"] = wgraj(api, b"")
    with monkeypatch.context() as m:
        m.setattr(api.core, "UPLOAD_MAX", 3)
        sprawdzone["duzy"] = wgraj(api)
    with monkeypatch.context() as m:
        def odmowa(*_a):
            raise OSError(28, "No space left on device")
        m.setattr(type(api.core.JARVO_DIR), "replace", odmowa)
        sprawdzone["dysk"] = wgraj(api)
        assert api.skrzynka() == []                       # także pusta rezerwacja nazwy
    assert {k: r.status_code for k, r in sprawdzone.items()} == {"pusty": 400, "duzy": 413, "dysk": 507}
    for r in sprawdzone.values():
        b = r.json()["blad"]
        assert b["komunikat"] and b["komunikat_en"] and b["komunikat"] != b["komunikat_en"]
    r = wgraj(api)
    assert r.status_code == 200 and r.json()["name"] == "raport.pdf" and api.skrzynka() == ["raport.pdf"]
    assert wgraj(api).json()["name"] == "raport-2.pdf"


@pytest.mark.parametrize("jezyk,zdanie", [("pl", "Pusty plik"), ("en", "The file is empty")])
def test_odmowa_pliku_w_jezyku_panelu(tmp_path, jezyk, zdanie):
    """Prawdziwy klient panelu (10-api.js) czyta odmowę trasy w języku właściciela."""
    src = Path(__file__).resolve().parents[1] / "hq" / "web" / "src" / "10-api.js"
    skrypt = tmp_path / "p.cjs"
    skrypt.write_text("""
const vm = require("vm"), fs = require("fs");
const kod = fs.readFileSync(process.argv[2], "utf8");
const od = kod.indexOf("async function rawFetch"), k = vm.createContext({ console, JSON,
  basePath: () => "", authHeaders: () => ({}), isPL: () => process.argv[3] === "pl",
  fetch: async () => ({ ok: false, status: 400, json: async () => JSON.parse(process.argv[4]) }) });
vm.runInContext(kod.slice(od, kod.indexOf("\\n}\\n", od) + 3) +
  '\\nrawFetch("/upload").catch((e) => console.log(e.message));', k);
""", encoding="utf-8")
    cialo = json.dumps({"blad": {"kod": "pusty_plik", "komunikat": "Pusty plik", "komunikat_en": "The file is empty"}})
    w = subprocess.run(["node", str(skrypt), str(src), jezyk, cialo], capture_output=True, text=True, timeout=20)
    assert w.stdout.strip() == zdanie, w.stderr


def test_status_mowi_ze_brama_nie_odpowiada_w_obu_jezykach(swiat, monkeypatch):
    s = swiat
    wid = s.k.post(f"{P}/rozmowy", json={"tytul": "Stan"}).json()["watek"]["id"]
    s.brama.niedostepna = True
    wyk = M.komendy.Wykonawca(m=M)
    monkeypatch.setattr(wyk, "opcje_profilu", lambda *_a: None)
    k = M.komendy.Kontekst(sil=s.sil, watek=s.sil.db.watek(wid), agent="jarvo", zaplecze="hermes", nazwa="Jarvo",
                           wpis_omp=None)
    w = na_silniku(s, wyk._status(k, ""))
    tekst, tekst_en = "\n".join(w.pl), "\n".join(w.en)
    assert "Model: nie wiadomo, brama nie odpowiada" in tekst
    assert "Model: unknown, the gateway is not responding" in tekst_en and "niedostepna" not in tekst_en


@pytest.mark.parametrize("odpowiedz,oczekiwane", [(b"[1]", "[1]"), (b"null", "null"), (b"\xff\xfe", "Gateway (500)"),
                                                  (b'{"error": {"code": "x_y"}}', "x_y")])
def test_stary_czat_agenta_zawsze_konczy_sie_komunikatem(api, monkeypatch, odpowiedz, oczekiwane):
    monkeypatch.setattr(api, "_agent", lambda n: {"name": n})
    monkeypatch.setattr(api, "_api_target", lambda n: ("http://brama.test", "k"))

    async def sesja(*_a):
        return "s1"

    monkeypatch.setattr(api, "_ensure_session", sesja)
    klient = api.httpx.AsyncClient
    monkeypatch.setattr(api.httpx, "AsyncClient", lambda **kw: klient(
        transport=T.httpx.MockTransport(lambda r: T.httpx.Response(500, content=odpowiedz))))
    r = api.klient.post(f"{P}/chat/jarvo/send", json={"message": "cześć"})
    assert r.text.startswith("event: error\ndata: ") and oczekiwane in json.loads(r.text.split("data: ", 1)[1])["message"]
