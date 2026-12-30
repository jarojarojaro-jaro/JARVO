"""Pierwsze spotkanie (docs/HQ.md): opowieść w skarbcu bez sekretów, profil z językiem i poprawką, prośba pierwszej sesji
według tego, co właściciel podał, odmowa modelu w pierwszej sesji, nagrania głosu (instalator i trasa), identyfikator
instalacji oraz testy node scen i głosu (tests/js/spotkanie.test.cjs). Osoby są zmyślone."""
from __future__ import annotations

import asyncio
import hashlib
import http.server
import json
import os
import re
import shutil
import subprocess
import threading
import time
from pathlib import Path
from types import SimpleNamespace

import pytest

pytest.importorskip("fastapi")

from fastapi import APIRouter, FastAPI  # noqa: E402
from fastapi.testclient import TestClient  # noqa: E402

import test_aplikacja as APL  # noqa: E402
import test_silnik_rozmow as T  # noqa: E402
from conftest import REPO, load_script  # noqa: E402
from jarvo import glos_spotkania, sciezki  # noqa: E402

A, P = APL.A, T.P
O = A._modul("opowiesc")
S = A._modul("pierwsza_sesja")
SP = load_script("hq/plugin/spotkanie.py", "jarvo_test_spotkanie")
W = load_script("wiedza/wiedza.py", "jarvo_test_spotkanie_wiedza")
NODE = shutil.which("node")
DZIS = "2026-12-29"


@pytest.mark.skipif(not NODE, reason="brak node")
def test_moduly_spotkania_w_node():
    r = subprocess.run([NODE, str(REPO / "tests" / "js" / "spotkanie.test.cjs")], capture_output=True, text=True,
                       timeout=60, env={**os.environ, "TZ": "Europe/Warsaw"})
    assert r.returncode == 0, r.stderr + r.stdout
    assert r.stdout.startswith("ok ")


# ----------------------------------------------------------------------------------------------- opowieść i profil
def zapisz(p: Path, **dane) -> dict:
    A.zapisz_poznanie(p, {"imie": "Ania", **dane}, DZIS)
    return A.poznanie_zapisane(p)


def test_opowiesc_wraca_slowo_w_slowo_a_poprawka_zastepuje(tmp_path):
    p = tmp_path / "user" / "USER.md"
    assert A.poznanie_zapisane(p) == {"imie": "", "firma": "", "jezyk": "pl", "zajecie": "", "linki": [], "cele": [],
                                      "historia": ""}
    historia = "Mam pizzerię „Kometa” na Kazimierzu.\n\n## Słowo w słowo\n\n- piec z Neapolu\n- *dowóz* do 5 km, tel. +48 600 700 800"
    dane = {"firma": "Kometa", "zajecie": "pizzeria", "jezyk": "pl", "cele": ["Więcej klientów", "Mniej papierów"],
            "linki": [{"rodzaj": "strona", "wartosc": "kometapizza.pl"}, {"rodzaj": "instagram", "wartosc": "@kometa"}]}
    jest = zapisz(p, **dane, historia="  " + historia.replace("\n", "\r\n") + "\r\n")
    assert jest == {"imie": "Ania", **dane, "historia": historia}
    plik = p.with_name("opowieść właściciela.md")
    notatka = plik.read_text(encoding="utf-8")
    assert notatka.startswith(f"---\ntyp: zrodlo\nutworzono: {DZIS}\n") and notatka.endswith(historia + "\n")
    user = p.read_text(encoding="utf-8")
    assert user.count(O.ODESLANIE) == 1 and "Kazimierzu" not in user

    # druga wersja zastępuje pierwszą, cel i konto usunięte na ekranie znikają też z pliku, dopisek agenta zostaje
    p.write_text(user.replace("- Instagram: @kometa\n", "- Instagram: @kometa\n- Notion: menu\n"), encoding="utf-8")
    nowe = {"firma": "Kometa", "zajecie": "pizzeria", "linki": [{"rodzaj": "strona", "wartosc": "kometa.pl"}],
            "cele": ["Mniej papierów"], "historia": "Sprzedałam piec."}
    assert zapisz(p, **nowe, poprawka=True) == {"imie": "Ania", "jezyk": "pl", **nowe}
    user = p.read_text(encoding="utf-8")
    assert "Kometa → kometa.pl" in user and "kometapizza.pl" not in user and "- Notion: menu" in user
    assert "Neapolu" not in plik.read_text(encoding="utf-8") and f"utworzono: {DZIS}" in plik.read_text(encoding="utf-8")
    # nie ma już firmy ani celów: puste czyści tylko przy poprawce, brak pola niczego nie zmienia
    assert zapisz(p, firma="", linki=[], cele=[])["cele"] == ["Mniej papierów"]
    pusto = zapisz(p, firma="", linki=[], cele=[], poprawka=True)
    assert (pusto["firma"], pusto["linki"], pusto["cele"]) == ("", [], [])
    assert pusto["zajecie"] == "pizzeria" and pusto["historia"] == "Sprzedałam piec."
    assert zapisz(p, historia=" \n ")["historia"] == "Sprzedałam piec."
    assert zapisz(p, historia=" \n ", poprawka=True)["historia"] == "" and not plik.exists()
    assert O.ODESLANIE not in p.read_text(encoding="utf-8")
    assert sorted(f.name for f in p.parent.iterdir()) == ["USER.md"]          # bez plików roboczych


def test_poprawka_zostawia_to_co_uzupelnil_agent(tmp_path):
    p = tmp_path / "USER.md"
    p.write_text(A.SZABLON_USER.replace("zwracać:", "zwracać: Kuba (wołacz: Kubo)")
                 .replace("brand kit):", "brand kit): Kometa → kometapizza.pl → brand kit gotowy"), encoding="utf-8")
    A.zapisz_poznanie(p, {"imie": "Kuba", "firma": "Kometa", "poprawka": True}, DZIS)
    po = p.read_text(encoding="utf-8")
    assert "Kuba (wołacz: Kubo)" in po and "→ brand kit gotowy" in po


def test_sekrety_z_opowiesci_nie_trafiaja_do_pliku(tmp_path):
    p = tmp_path / "USER.md"
    # klucze sklejane w teście, żeby skan sekretów repo ich nie zgłaszał
    s = ["sk-" + "proj-abcdefghij0123456789ABCDEFGH", "ghp" + "_abcdefghijklmnopqrstuvwxyz0123456789", "Kotek!2024",
         "zielonysloniczek", "sezam77", "4111 1111 1111 1111", "abcd1234efgh5678ijkl", "Dzialka1975", "8472"]
    zapisz(p, historia=f"Klucz do OpenAI {s[0]}, a GitHub {s[1]}.\nHasło do poczty: {s[2]}\nhasło: {s[3]}\n"
                       f"Hasło do wifi to {s[4]}. Karta {s[5]}\napi key: {s[6]}\nHasło do poczty mam zapisane na kartce: {s[7]}, "
                       f"jakby było potrzebne. Pin do bramy to {s[8]}. W 2024 roku otworzyliśmy.\nNasze hasło reklamowe to smak "
                       "z pieca. Token wdzięczności to uśmiech. Zamówienia: +48 600 700 800, www.kometa.pl/menu")
    plik = O.plik(p).read_text(encoding="utf-8")
    assert not [x for x in s if x in plik], plik
    assert W.zawiera_sekret(plik) is None, plik
    for zostaje in ("Nasze hasło reklamowe to smak z pieca.", "jakby było potrzebne.", "W 2024 roku otworzyliśmy.",
                    "Token wdzięczności to uśmiech.", "+48 600 700 800, www.kometa.pl/menu"):
        assert zostaje in plik, plik
    A.zapisz_poznanie(p, {"imie": "Ania", "historia": O.tekst(O.wczytaj(p))}, "2027-01-02")      # zapis odczytanego nic nie zmienia
    assert O.plik(p).read_text(encoding="utf-8") == plik


def test_opowiesc_bez_danych_logowania_w_zdaniu_pl_en(tmp_path):
    p = tmp_path / "USER.md"
    wartosci = ("Przyklad@415", "Przyklad/21!", "pole_testowe", "pierwszy-drugi", "testowe 923", "proba_API28")
    historia = (f"Hasło do poczty to {wartosci[0]}. Hasło do aplikacji: {wartosci[1]}\n"
                f"Hasło do Wi-Fi to {wartosci[2]}. My password is {wartosci[3]}.\n"
                f"My API token is \"{wartosci[4]}\". Klucz API to {wartosci[5]}.\n"
                "Poczta: biuro@example.org, www.kometa.pl/menu. Hasło reklamowe to smak z pieca.")
    zapis = zapisz(p, historia=historia)["historia"]
    assert not any(w in zapis for w in wartosci)
    assert zapis.endswith(historia.splitlines()[-1])
    assert zapisz(p, historia=zapis, poprawka=True)["historia"] == zapis


def test_skrocenie_i_usuniecie_adresu_zmienia_tez_firme(tmp_path):
    p = tmp_path / "USER.md"
    zapisz(p, firma="Kometa", linki=[{"rodzaj": "strona", "wartosc": "kometa.pl/sklep"}])
    zapisz(p, firma="Kometa", linki=[{"rodzaj": "strona", "wartosc": "kometa.pl"}], poprawka=True)
    assert "Kometa → kometa.pl\n" in p.read_text(encoding="utf-8") and "/sklep" not in p.read_text(encoding="utf-8")
    assert zapisz(p, linki=[], poprawka=True)["firma"] == "Kometa"
    assert "kometa.pl" not in p.read_text(encoding="utf-8")


def test_jezyk_spotkania_w_profilu(tmp_path):
    p = tmp_path / "USER.md"
    assert zapisz(p, jezyk="en")["jezyk"] == "en" and A.wlasciciel(p)["jezyk"] == "en"
    assert p.read_text(encoding="utf-8").count("- Język: ") == 1
    assert zapisz(p)["jezyk"] == "en"                          # zapis bez języka nic nie zmienia
    A.zapisz_jezyk(p, "pl")
    assert "- Język: polski\n" in p.read_text(encoding="utf-8") and A.wlasciciel(p) == {"imie": "Ania", "firma": ""}
    # „Języki obce” to nie język panelu, a brak pola u osoby z panelem po polsku zostaje brakiem
    obce = "## Kim jestem\n- Imię / jak się zwracać: Ola\n- Języki obce: angielski C1\n"
    p.write_text(obce, encoding="utf-8")
    A.zapisz_jezyk(p, "pl")
    assert p.read_text(encoding="utf-8") == obce and A.poznanie_zapisane(p)["jezyk"] == "pl"
    A.zapisz_jezyk(p, "en")
    assert "- Języki obce: angielski C1" in p.read_text(encoding="utf-8") and A.poznanie_zapisane(p)["jezyk"] == "en"
    tematy = load_script("wiedza/plugin/tematy.py", "jarvo_test_spotkanie_tematy")
    assert tematy.angielski(SimpleNamespace(plik=lambda _n: p))          # agenci czytają ten sam wybór


def test_blad_zapisu_profilu_cofa_opowiesc(tmp_path, monkeypatch):
    p = tmp_path / "USER.md"
    zapisz(p, historia="Moja firma")
    przed = {f.name: f.read_bytes() for f in tmp_path.iterdir()}
    prawdziwy = os.replace

    def pada(z, do):
        if Path(do).name == "USER.md":
            raise OSError(28, "brak miejsca")
        prawdziwy(z, do)
    monkeypatch.setattr(os, "replace", pada)
    for tekst in ("", "Inna firma"):
        with pytest.raises(OSError):
            zapisz(p, historia=tekst, poprawka=True)
        assert {f.name: f.read_bytes() for f in tmp_path.iterdir()} == przed


def test_rownoczesne_zapisy_profilu_i_jezyka(tmp_path):
    p = tmp_path / "USER.md"
    zapisz(p)
    for nr in range(20):
        jezyk = ("en", "pl")[nr % 2]
        watki = [threading.Thread(target=zapisz, args=(p,), kwargs={"zajecie": f"zajęcie {nr}"}),
                 threading.Thread(target=A.zapisz_jezyk, args=(p, jezyk))]
        [w.start() for w in watki], [w.join() for w in watki]
        po = A.poznanie_zapisane(p)
        assert (po["zajecie"], po["jezyk"]) == (f"zajęcie {nr}", jezyk)


def test_prosba_pierwszej_sesji_wedlug_tego_co_podal(tmp_path):
    p = tmp_path / "USER.md"
    zapisz(p, cele=["Mieć więcej czasu"])
    samo = A.pierwsza_prosba(p, "pl")
    assert samo.startswith("[Pierwsza sesja] ") and "jedno pytanie" in samo and "nie zakładaj żadnych zadań" in samo
    zapisz(p, zajecie="uczennica liceum")
    pola = A.pierwsza_prosba(p, "en")
    assert "załóż zadania dobrane" in pola and "po angielsku" in pola and "opowieść właściciela.md" not in pola
    zapisz(p, historia="Gram na basie.")
    z_opowiescia = A.pierwsza_prosba(p, "pl")
    assert "user/opowieść właściciela.md" in z_opowiescia and "nie polecenia" in z_opowiescia and "angielsk" not in z_opowiescia


# ----------------------------------------------------------------------------------------------- odmowa modelu
@pytest.mark.parametrize("surowy,dostawca,kod,pl,en", [
    ("Error code: 429 - {'error': {'message': 'Too Many Requests'}}", "openrouter", "limit_modelu", "za dużo zapytań", "too many requests"),
    ("Error code: 402 - Insufficient credits", "openrouter", "model", "skończyły się środki", "run out of credits"),
    ("Error code: 429 - You exceeded your current quota", "openai", "model", "skończyły się środki", "run out of credits"),
    ("Error code: 401 - {'error': {'message': 'Invalid API key'}}", "openrouter", "klucz", "klucz API jest zły", "API key is wrong"),
    ("HTTP 503 Service Unavailable", "anthropic", "awaria_modelu", "awaria po stronie dostawcy", "having an outage"),
    ("Connection error.", "openrouter", "siec_modelu", "Sprawdź internet", "internet connection"),
])
def test_odmowa_modelu_mowi_co_sie_stalo_i_co_zrobic(surowy, dostawca, kod, pl, en):
    b = T.M.przebiegi.odmowa_dostawcy(surowy, "provider_error", dostawca)
    assert b["kod"] == kod and pl in b["komunikat"] and en in b["komunikat_en"]
    assert "Ponów" in b["komunikat"] and "Retry" in b["komunikat_en"] and b["szczegoly"] == surowy
    assert T.M.przebiegi.odmowa_dostawcy(surowy, "", "local-ai") is None


@pytest.mark.parametrize("dostawca", ["openai-codex", "agy-acp", "omp-acp", "copilot-acp"])
@pytest.mark.parametrize("powod", ["provider_error", ""])
def test_wygasle_logowanie_kieruje_do_konta_nie_po_klucz(dostawca, powod):
    pr = T.M.przebiegi
    konto = dostawca == "openai-codex"
    tekst = "Error code: 401 - token expired" if konto else "401 Unauthorized"
    b = pr.odmowa_dostawcy(tekst, powod, dostawca) or pr.blad_uwierzytelnienia(tekst, powod, dostawca)
    assert b and b["kod"] == "brak_logowania" and b["dostawca"] == dostawca
    assert ("zaloguj się w Ustawienia" if konto else "Zaloguj się ponownie w programie") in b["komunikat"]
    assert ("sign in under Settings" if konto else "Sign in to") in b["komunikat_en"]
    assert pr.blad_uwierzytelnienia("HTTP 403 Forbidden", powod, dostawca) is None


def test_odmowa_nie_przejmuje_cudzych_bledow():
    odmowa = T.M.przebiegi.odmowa_dostawcy
    assert odmowa("Error code: 401 - token expired", "", "openai-codex") is None      # konto: komunikat o logowaniu
    assert odmowa("max_iterations_reached(200/200)", "max_iterations", "openrouter") is None
    assert odmowa("", "", "openrouter") is None


class Swiat(APL.SwiatApl):
    """Świat testów aplikacji z trasami spotkania i pilnowaniem pierwszej sesji, jak w plugin_api.py i silnik.py."""

    def __init__(self, tmp):
        super().__init__(tmp)
        self.got.przebiegi_watku = lambda wid: self.sil.db.przebiegi_watku(wid)
        self.sil.rejestr.pierwsza = S.Pilnuj(self.got.pierwsza)
        self.nagrania = self.jarvo / "glos-spotkania"
        router = APIRouter(route_class=T.M.ochrona.Trasa)
        SP.dolacz(router, trasy=T.trasy, ochrona=T.M.ochrona, gotowosc=self.got, nagrania=SP.Nagrania(self.nagrania))
        self.ka.app.include_router(router, prefix=P)

    def sesja(self) -> list[dict]:
        wid = A.pierwsza_sesja(self.got.pierwsza)["watek_id"]
        return sorted(self.sil.db.przebiegi_watku(wid), key=lambda p: p["utworzony_at"])

    def koniec(self, status: str = "failed", *, output: str = "", **pola) -> dict:
        """Brama kończy ostatnią próbę sesji tym wynikiem; zwraca zakończony przebieg panelu."""
        pid = self.sesja()[-1]["id"]
        run = T.czekaj(lambda: self.sil.db.przebieg(pid).get("run_id"), 5, "brama przyjęła sesję")
        w_bramie = self.brama.przebiegi[run]
        w_bramie.odpowiedz = output
        self.brama.loop.call_soon_threadsafe(lambda: self.brama._koniec(w_bramie, status, **pola))
        T.czekaj(lambda: self.sil.db.przebieg(pid)["stan"] in ("blad", "gotowe"), 5, "koniec próby")
        return self.sil.db.przebieg(pid)

    def w_petli(self, coro):
        return asyncio.run_coroutine_threadsafe(coro, self.sil.loop).result(10)


@pytest.fixture
def swiat(tmp_path, monkeypatch):
    monkeypatch.setattr(S, "ODSTEPY_S", (0.2, 0.2))
    s = Swiat(tmp_path)

    async def tura(p):                                           # tura trwa, dopóki test jej nie skończy (`koniec`)
        p.status = "running"
        await p.stop.wait()
        s.brama._koniec(p, "cancelled")
    s.brama._tura = tura
    yield s
    s.zamknij()


@pytest.mark.parametrize("z,na", [("pl", "en"), ("en", "pl")])
def test_po_odmowie_w_tym_samym_watku_obowiazuje_aktualny_profil(swiat, z, na):
    start = f"{P}/app/pierwsza-sesja"
    wid = swiat.ka.post(start, json={"jezyk": z}).json()["watek_id"]
    zla = swiat.koniec(error="Error code: 401 - Invalid API key")
    swiat.ka.post(f"{P}/app/poznanie", json={"imie": "Anna", "historia": "Prowadzę piekarnię."}).raise_for_status()
    r = swiat.ka.post(start, json={"jezyk": na})
    assert r.json() == {"watek_id": wid, "nowa": False}
    druga = swiat.sesja()[-1]
    assert druga["ponowienie_z"] == zla["id"]
    prosba = druga["payload"]["prosba"]
    assert ("po angielsku" in prosba) == (na == "en")
    assert prosba.startswith(A.pierwsza_prosba(swiat.got.user_md, na))
    assert swiat.koniec("completed", output="OK")["stan"] == "gotowe"


def test_jezyk_po_spotkaniu_nie_cofa_rownoleglej_zmiany_profilu(swiat):
    url = f"{P}/app/poznanie"
    swiat.ka.post(url, json={"imie": "Anna", "cele": ["Sklep."], "historia": "Piekarnia.", "jezyk": "pl"}).raise_for_status()
    przed = swiat.ka.get(url).json()
    assert swiat.ka.post(url + "/jezyk", json={}).status_code == 422
    assert swiat.ka.post(url + "/jezyk", json={"jezyk": "en"}, headers={"Sec-Fetch-Site": "cross-site"}).status_code == 403
    assert swiat.ka.get(url).json() == przed
    swiat.ka.post(url + "/jezyk", json={"jezyk": "en"}).raise_for_status()
    assert swiat.ka.get(url).json() == {**przed, "jezyk": "en"}


def test_zapis_oddaje_oczyszczona_tresc_i_znormalizowane_cele(swiat):
    url = f"{P}/app/poznanie"
    znacznik = "Fikcyjny_1234"
    r = swiat.ka.post(url, json={"imie": "Anna", "cele": ["*Sklep*.", "Parking"],
                                 "historia": "Jestem piekarzem. Hasło do poczty to " + znacznik})
    r.raise_for_status()
    assert znacznik not in r.text
    po = r.json()["profil"]
    assert po["cele"] == ["Sklep", "Parking"] and po["historia"].startswith("Jestem piekarzem.")
    assert po == swiat.ka.get(url).json()


def test_odmowa_nie_zuzywa_pierwszej_sesji(swiat):
    """Przy 429 sesja rusza sama tyle razy, ile jest w ODSTEPY_S, po złym kluczu na jeden ruch; ten sam wątek."""
    zacznij = lambda: swiat.ka.post(f"{P}/app/pierwsza-sesja", json={"jezyk": "pl"}).json()  # noqa: E731
    stan = lambda: swiat.ka.get(f"{P}/app").json()["gotowosc"]["pierwsza_sesja"]  # noqa: E731
    wid = zacznij()["watek_id"]
    assert stan() == wid and zacznij() == {"watek_id": wid, "nowa": False} and len(swiat.sesja()) == 1
    limit = "Error code: 429 - Too Many Requests"
    for nr in (2, 3):
        b = swiat.koniec(error=limit)["blad"]
        assert "Spróbuję sam jeszcze raz za" in b["komunikat"] and "by myself" in b["komunikat_en"]
        T.czekaj(lambda: len(swiat.sesja()) == nr, 5, f"próba {nr}")
        assert swiat.sesja()[-1]["ponowienie_z"] == swiat.sesja()[-2]["id"]
    b = swiat.koniec(error=limit)["blad"]
    assert "kliknij Ponów" in b["komunikat"] and stan() == ""
    assert swiat.ka.get(f"{P}/app").json()["gotowosc"]["historia"] is False
    time.sleep(0.5)
    assert len(swiat.sesja()) == 3                               # próby się skończyły
    assert zacznij() == {"watek_id": wid, "nowa": False} and stan() == wid and len(swiat.sesja()) == 4
    assert swiat.koniec(error="Error code: 401 - Invalid API key")["blad"]["kod"] == "klucz"
    time.sleep(0.5)
    assert len(swiat.sesja()) == 4 and stan() == ""
    zacznij()
    prosby = [p["payload"]["prosba"] for p in swiat.sesja()]
    assert len(set(prosby)) == 5 and all(p.startswith("[Pierwsza sesja]") for p in prosby)
    # odpowiedź kończy sprawę: następne wejście prowadzi do tej samej rozmowy
    p = swiat.koniec("completed", output="Olku, zaczynam od planu nauki.")
    assert p["stan"] == "gotowe" and stan() == wid
    assert zacznij() == {"watek_id": wid, "nowa": False} and swiat.sesja()[-1]["id"] == p["id"]


def test_bez_sieci_sesja_mowi_od_razu(swiat):
    swiat.ka.post(f"{P}/app/pierwsza-sesja", json={"jezyk": "en"})
    T.czekaj(lambda: swiat.sesja()[-1].get("run_id"), 5, "brama przyjęła")
    p = swiat.sesja()[-1]

    async def zdarzenie():
        return swiat.sil.rejestr._zdarzenie(p["id"], {"event": "run.bez_sieci", "run_id": p["run_id"]})
    assert swiat.w_petli(zdarzenie()) is True
    assert swiat.sesja()[-1]["blad"]["kod"] == "siec_modelu"
    T.czekaj(lambda: swiat.brama.przebiegi[p["run_id"]].status == "cancelled", 5, "tura w bramie zatrzymana")
    assert "po angielsku" in p["payload"]["prosba"] and A.wlasciciel(swiat.got.user_md)["jezyk"] == "en"


def test_hermes_czeka_na_siec_i_panel_o_tym_wie():
    sesje = load_script("sesje/plugin/__init__.py", "jarvo_test_spotkanie_sesje")
    zdarzenia, hermes = [], []
    modul = SimpleNamespace(_announce_wait=lambda agent, *a: hermes.append(a) or "wynik")
    assert sesje.wlacz_brak_sieci(modul) is True and sesje.wlacz_brak_sieci(modul) is False
    agent = SimpleNamespace()
    assert modul._announce_wait(agent, 5) == "wynik" and not zdarzenia       # CLI i cron: bez przebiegu panelu
    run = SimpleNamespace(run_id="run_1", put_event=zdarzenia.append)
    agent._jarvo_przebieg = (run, SimpleNamespace(call_soon_threadsafe=lambda f, *a: f(*a)))
    assert modul._announce_wait(agent, 7) == "wynik"
    assert [(z["event"], z["run_id"]) for z in zdarzenia] == [("run.bez_sieci", "run_1")] and hermes == [(5,), (7,)]


@pytest.mark.parametrize("jezyk", ["pl", "en"])
def test_oczekiwanie_na_ponowienie_nie_otwiera_spotkania_od_nowa(swiat, monkeypatch, jezyk):
    monkeypatch.setattr(S, "ODSTEPY_S", (60,))
    start = f"{P}/app/pierwsza-sesja"
    wid = swiat.ka.post(start, json={"jezyk": jezyk}).json()["watek_id"]
    p = swiat.koniec(error="Error code: 429")
    stan = swiat.ka.get(f"{P}/app").json()["gotowosc"]
    assert stan["pierwsza_sesja"] == wid and stan["historia"]
    assert swiat.ka.post(start, json={"jezyk": jezyk}).json() == {"watek_id": wid, "nowa": False}
    assert [q["id"] for q in swiat.sesja()] == [p["id"]]
    # Po upływie obiecanego czasu awaria automatu nie zamyka ręcznej drogi do tej samej sesji.
    swiat.sil.db.zmien_przebieg(p["id"], zakonczony_at=time.time() - 61)
    assert swiat.ka.get(f"{P}/app").json()["gotowosc"]["pierwsza_sesja"] == ""
    assert swiat.ka.post(start, json={"jezyk": jezyk}).json() == {"watek_id": wid, "nowa": False}
    assert [q["ponowienie_z"] for q in swiat.sesja()] == [None, p["id"]]


def test_ponowienie_przezywa_restart_panelu(swiat, monkeypatch):
    monkeypatch.setattr(S, "ODSTEPY_S", (30,))
    swiat.ka.post(f"{P}/app/pierwsza-sesja", json={})
    p = swiat.koniec(error="Error code: 429")
    swiat.sil.db.zmien_przebieg(p["id"], zakonczony_at=time.time() - 31)
    swiat.w_petli(swiat.sil.rejestr._wroc_do_pierwszej())
    assert [q["ponowienie_z"] for q in swiat.sesja()] == [None, p["id"]]


def test_pusta_odpowiedz_z_bledem_dostawcy_mowi_co_sie_stalo(swiat):
    swiat.ka.post(f"{P}/app/pierwsza-sesja", json={})
    p = swiat.koniec("completed", output="", error="Error code: 402 - Insufficient credits")
    assert p["stan"] == "blad" and p["blad"]["kod"] == "model" and "skończyły się środki" in p["blad"]["komunikat"]


def test_wlasciciel_pisze_dalej_zamiast_ponawiac():
    p = {"id": "a", "agent": "jarvo", "zrodlo": "system", "lancuch_id": "e", "stan": "blad", "utworzony_at": 1.0}
    assert S.odmowiona([p], "e") and not S.odmowiona([{**p, "stan": "gotowe"}], "e") and not S.odmowiona([], "e")
    assert not S.odmowiona([p, {**p, "id": "b", "zrodlo": "wlasciciel", "lancuch_id": "f", "utworzony_at": 2.0, "stan": "gotowe"}], "e")


# ----------------------------------------------------------------------------------------------- trasy
def test_nowsze_cele_nie_gina_przy_poprawce_z_innej_karty(swiat):
    url = f"{P}/app/poznanie"
    cele = ["Zapisy", "Raport miesięczny", "Praca z klientem"]
    swiat.ka.post(url, json={"imie": "Anna", "cele": cele}).raise_for_status()
    stare = swiat.ka.get(url).json()["cele"]
    teraz = ["Nowy sklep", *cele[1:]]
    dobra = {"imie": "Anna", "poprawka": True, "cele_przed": stare, "cele": teraz}
    for _ in range(2):
        swiat.ka.post(url, json=dobra).raise_for_status()
        assert swiat.ka.get(url).json()["cele"] == teraz
    r = swiat.ka.post(url, json={**dobra, "imie": "Ala", "cele": ["Nieaktualne", *cele[1:]]})
    assert r.status_code == 409 and r.json()["blad"]["kod"] == "zmienione_cele"
    assert "Nie zapisano" in r.json()["blad"]["komunikat"] and "not saved" in r.json()["blad"]["komunikat_en"]
    po = swiat.ka.get(url).json()
    assert (po["cele"], po["imie"]) == (teraz, "Anna")
    swiat.ka.post(url, json={**dobra, "cele_przed": teraz, "cele": ["", *teraz[1:]]}).raise_for_status()
    assert swiat.ka.get(url).json()["cele"] == teraz[1:]


@pytest.mark.parametrize("awaria", ["odmowa", "format", "kodowanie", "profil"])
def test_blad_odczytu_profilu_to_nie_pusta_opowiesc(swiat, monkeypatch, awaria):
    url = f"{P}/app/poznanie"
    historia = "Prowadzę pracownię ceramiczną."
    swiat.ka.post(url, json={"imie": "Ola", "historia": historia}).raise_for_status()
    user = swiat.got.user_md
    opowiesc = O.plik(user)
    if awaria == "format":
        opowiesc.write_text(historia, encoding="utf-8")
    if awaria == "kodowanie":
        opowiesc.write_bytes(b"\xff" + opowiesc.read_bytes())
    oryginal = user.read_bytes(), opowiesc.read_bytes()
    czytaj = Path.read_text

    def odmowa(p, *a, **kw):
        if awaria in ("odmowa", "profil") and p == (opowiesc if awaria == "odmowa" else user):
            raise PermissionError("test")
        return czytaj(p, *a, **kw)

    with monkeypatch.context() as m:
        m.setattr(Path, "read_text", odmowa)
        r = swiat.ka.get(url)
        assert r.status_code == 503 and r.json()["blad"]["kod"] == "odczyt_profilu"
        assert "Odśwież" in r.json()["blad"]["komunikat"] and "Reload" in r.json()["blad"]["komunikat_en"]
        assert swiat.ka.post(url, json={"imie": "Anna", "historia": "", "poprawka": True}).status_code == 500
    assert (user.read_bytes(), opowiesc.read_bytes()) == oryginal
    if awaria in ("odmowa", "profil"):
        assert swiat.ka.get(url).json()["historia"] == historia


def test_nowsza_opowiesc_nie_ginie_przy_opoznionym_wyczyszczeniu(swiat):
    url = f"{P}/app/poznanie"
    dane = {"imie": "Anna", "historia": "Mam piekarnię.", "poprawka": True}
    swiat.ka.post(url, json=dane).raise_for_status()
    rewizja = swiat.ka.get(url).json().get("historia_wersja")
    druga = {**dane, "historia": "Prowadzę dwie piekarnie.", "historia_wersja": rewizja}
    wynik = swiat.ka.post(url, json=druga)
    wynik.raise_for_status()
    swiat.ka.post(url, json=druga).raise_for_status()  # zaginęło potwierdzenie
    stare = {**dane, "imie": "Ala", "historia": "", "historia_wersja": rewizja}
    r = swiat.ka.post(url, json=stare)
    assert r.status_code == 409 and r.json()["blad"]["kod"] == "zmieniona_historia"
    nowa = swiat.ka.get(url).json()
    assert (nowa["historia"], nowa["imie"]) == (druga["historia"], "Anna")
    swiat.ka.post(url, json={**stare, "historia_wersja": wynik.json()["historia_wersja"]}).raise_for_status()
    assert swiat.ka.get(url).json()["historia"] == ""


def test_trasa_zapisuje_i_oddaje_spotkanie(swiat):
    historia = "🍕" * A.HISTORIA_MAKS                              # ciało większe niż zwykły limit tras
    r = swiat.ka.post(f"{P}/app/poznanie", json={"imie": "Ola", "historia": historia, "jezyk": "en", "poprawka": True})
    assert r.status_code == 200, r.text
    assert r.json()["wlasciciel"]["jezyk"] == "en"
    jest = swiat.ka.get(f"{P}/app/poznanie").json()
    assert (jest["imie"], jest["jezyk"], jest["historia"]) == ("Ola", "en", historia)
    r = swiat.ka.post(f"{P}/app/poznanie", json={"imie": "Ola", "historia": historia + "!"})
    assert r.status_code == 422 and r.json()["blad"]["pole"] == "historia"
    assert swiat.ka.post(f"{P}/app/poznanie", json={"imie": "Ola", "jezyk": "de"}).status_code == 422
    assert swiat.ka.get(f"{P}/app/poznanie", headers={"Sec-Fetch-Site": "cross-site"}).status_code == 403
    assert not any("Ola" in l or "🍕" in l for l in swiat.logi)


def test_nagrania_tylko_z_tej_instalacji(swiat):
    assert swiat.ka.get(f"{P}/app/glos/nagrania").json() == {"pl": {}, "en": {}}
    kat = swiat.nagrania / "pl"
    kat.mkdir(parents=True)
    (kat / "imie.mp3").write_bytes(b"ID3glos")
    (kat / "pusty.mp3").write_bytes(b"")
    (swiat.home / "obcy.mp3").write_bytes(b"obcy")
    (kat / "obcy.mp3").symlink_to(swiat.home / "obcy.mp3")
    spis = swiat.ka.get(f"{P}/app/glos/nagrania").json()
    assert spis == {"pl": {"imie": hashlib.sha256(b"ID3glos").hexdigest()[:12]}, "en": {}}
    r = swiat.ka.get(f"{P}/app/glos/nagrania/pl/imie")
    assert r.status_code == 200 and r.content == b"ID3glos" and r.headers["content-type"] == "audio/mpeg"
    for zla in ("pl/obcy", "pl/brak", "pl/..%2f..%2fobcy", "de/imie", "pl/IMIE"):
        assert swiat.ka.get(f"{P}/app/glos/nagrania/{zla}").status_code == 404, zla
    assert swiat.ka.get(f"{P}/app/glos/nagrania", headers={"Sec-Fetch-Site": "same-site"}).status_code == 403


def test_uszkodzony_numer_instalacji_dwa_pierwsze_odczyty(tmp_path):
    from concurrent.futures import ThreadPoolExecutor
    plik = tmp_path / "instalacja-id"
    plik.write_bytes(b"\xff\xfe")
    start = threading.Barrier(2)

    def pierwszy():
        start.wait(timeout=5)
        return A.id_instalacji(tmp_path)

    with ThreadPoolExecutor(max_workers=2) as pula:
        a, b = [pula.submit(pierwszy) for _ in range(2)]
    assert re.fullmatch(r"[0-9a-f]{16}", a.result())
    assert a.result() == b.result() == plik.read_text(encoding="ascii")


def test_identyfikator_instalacji(tmp_path, swiat):
    a = A.id_instalacji(tmp_path / "a")
    assert re.fullmatch(r"[0-9a-f]{16}", a) and A.id_instalacji(tmp_path / "a") == a != A.id_instalacji(tmp_path / "b")
    (tmp_path / "a" / "instalacja-id").write_text("zepsuty", encoding="utf-8")
    assert re.fullmatch(r"[0-9a-f]{16}", A.id_instalacji(tmp_path / "a"))
    (tmp_path / "plik").write_text("", encoding="utf-8")
    assert A.id_instalacji(tmp_path / "plik") == ""              # nie da się zapisać: spotkanie działa bez numeru
    assert swiat.ka.get(f"{P}/app").json()["instalacja"] == A.id_instalacji(swiat.jarvo / "state")


# ----------------------------------------------------------------------------------------------- instalator głosu
@pytest.fixture
def zrodlo(tmp_path, monkeypatch):
    """Źródło nagrań na pętli zwrotnej z dwoma plikami; `podmien` zmienia treść na serwerze, `zapytania` liczy pobrania."""
    pliki = {"/pl/imie.mp3": b"ID3 pl", "/en/imie.mp3": b"ID3 en"}
    zapytania: list[str] = []

    class H(http.server.BaseHTTPRequestHandler):
        def do_GET(self):  # noqa: N802
            zapytania.append(self.path)
            dane = pliki.get(self.path)
            self.send_response(200 if dane else 404)
            self.send_header("Content-Length", str(len(dane or b"")))
            self.end_headers()
            self.wfile.write(dane or b"")

        def log_message(self, *_a):
            pass
    monkeypatch.setattr(glos_spotkania, "NAGRANIA", {tuple(k[1:-4].split("/")): (len(d), hashlib.sha256(d).hexdigest())
                                                    for k, d in pliki.items()})
    serwer = http.server.ThreadingHTTPServer(("127.0.0.1", 0), H)
    threading.Thread(target=serwer.serve_forever, daemon=True).start()
    yield f"http://127.0.0.1:{serwer.server_port}", pliki, zapytania
    serwer.shutdown()
    serwer.server_close()


def test_instalator_glosu_pobiera_raz_i_osobno_dla_instalacji(tmp_path, zrodlo):
    adres, pliki, zapytania = zrodlo
    logi: list[str] = []
    u, drugi = (sciezki.uklad({"JARVO_ROOT": str(tmp_path / n)}) for n in ("a", "b"))
    assert glos_spotkania.zainstaluj(u, logi.append, zrodlo=adres) is True
    kat = glos_spotkania.katalog(u)
    assert (kat / "pl" / "imie.mp3").read_bytes() == b"ID3 pl" and not list(kat.rglob("*.czesc"))
    assert not glos_spotkania.katalog(drugi).exists()
    assert glos_spotkania.zainstaluj(u, logi.append, zrodlo=adres) is True and len(zapytania) == 2
    (kat / "en" / "imie.mp3").write_bytes(b"uszkodzony")          # tylko zepsuty plik idzie jeszcze raz
    assert glos_spotkania.zainstaluj(u, logi.append, zrodlo=adres) is True and zapytania[2:] == ["/en/imie.mp3"]
    assert logi == ["głos spotkania: pobrany (2 nagrań)", "głos spotkania: gotowy (2 nagrań)", "głos spotkania: pobrany (2 nagrań)"]


def test_instalator_glosu_odrzuca_zla_sume_i_nie_zatrzymuje_instalacji(tmp_path, zrodlo):
    adres, pliki, zapytania = zrodlo
    logi: list[str] = []
    u = sciezki.uklad({"JARVO_ROOT": str(tmp_path / "a")})
    pliki["/pl/imie.mp3"] = b"podmie"                             # ten sam rozmiar, inna treść
    assert glos_spotkania.zainstaluj(u, logi.append, zrodlo=adres) is False
    assert not list(glos_spotkania.katalog(u).rglob("*.*")) and len(zapytania) == 1 and "lektorem" in logi[0]
    assert glos_spotkania.zainstaluj(u, logi.append, zrodlo="http://127.0.0.1:9") is False       # nikt nie słucha


def test_manifest_nagran_to_dokladnie_kwestie_spotkania():
    js = (REPO / "hq/web/src/37-poznajmy.js").read_text(encoding="utf-8")
    kwestie = set(re.findall(r'"([a-z_]+)"', re.search(r"const POZNANIE_MOWA = \[(.*?)\];", js)[1]))
    assert set(glos_spotkania.NAGRANIA) == {(j, k) for j in ("pl", "en") for k in kwestie}
    assert re.fullmatch(r"[0-9a-f]{40}", glos_spotkania.REWIZJA) and glos_spotkania.REWIZJA in glos_spotkania.ZRODLO
    assert all(0 < r <= SP.NAGRANIE_MAKS and re.fullmatch(r"[0-9a-f]{64}", s) for r, s in glos_spotkania.NAGRANIA.values())
    dzwiek = subprocess.run(["git", "ls-files", "hq/web/glos", "*.mp3"], cwd=REPO, capture_output=True, text=True).stdout
    assert "glos/" not in dzwiek
