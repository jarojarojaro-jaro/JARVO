"""Aktualizacje i poranny brief (hq/plugin/aktualizacje.py, brief_dnia.py, raporty.py): od pliku rutyny do karty, odpowiedzi
w rozmowie agenta i wyniku. Prawdziwe archiwum, trasy, rozmowy.db i kolejka prac; atrapą jest tylko model, którego odpowiedzi
są wpisane w testach, i brama agentów, więc zlecona praca czeka w kolejce."""
import asyncio
import contextlib
import datetime as dt
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor
from types import SimpleNamespace

import pytest
from fastapi import FastAPI
from fastapi.testclient import TestClient

from conftest import REPO, load_script

akt = load_script("hq/plugin/aktualizacje.py", "jarvo_hq_aktualizacje")
rp, red, bd = akt.raporty, akt.red, akt.bd
rz = load_script("hq/plugin/rozmowy.py", "jarvo_test_akt_rozmowy")
pr = load_script("hq/plugin/przebiegi.py", "jarvo_test_akt_przebiegi")
ss = load_script("hq/plugin/strumien.py", "jarvo_test_akt_strumien")

GODZ = 3600.0
RUTYNY = {"jarvo": "jarvo-daily-brief", "jarvo-hacker": "hacker-raport", "jarvo-web": "web-raport"}
PUSTO = {"karty": []}


def czas(godz, dzien=24):
    return dt.datetime(2026, 12, dzien).timestamp() + godz * GODZ


class Panel:
    def __init__(self, tmp, petla):
        self.tmp, self.petla, self.teraz = tmp, petla, czas(7)
        self.stan = tmp / "jarvo" / "state"
        self.stan.mkdir(parents=True)
        self.hub, self.dziala, self.pytania = ss.Hub(), True, []
        self.db = self.na_petli(rz.Rozmowy, self.stan / "rozmowy.db", lambda: self.teraz)
        self.na_petli(self.db.migruj)
        self.na_petli(self.db.zsynchronizuj_rozmowcow, [
            *({"klucz": f"f:{p}", "profil": p, "nazwa": n} for p, n in (("jarvo", "Jarvo"), ("jarvo-hacker", "Hacker"), ("jarvo-web", "Web"))),
            {"klucz": "s:operator", "wpis": "operator", "nazwa": "Operator", "zaplecze": "omp"}])
        self.rejestr = pr.Rejestr(self.db, None, self.hub, czytnik=None, agenci=None, kontekst=None, scalanie=None, cialo=None,
                                  cialo_sha=None, blad_bramy=RuntimeError, zegar=lambda: self.teraz)
        self.odpowiedzi = {}
        self.czytnik = SimpleNamespace(odpowiedz_tury=lambda agent, sesje, mid: self.odpowiedzi.get(mid, ""))
        self.a = None
        self.otworz()

    def na_petli(self, fn, *arg):
        return self.petla.submit(fn, *arg).result()

    async def wykonaj_fn(self, fn, *arg):
        return await asyncio.get_running_loop().run_in_executor(self.petla, fn, *arg)

    def otworz(self):
        """Panel wstaje od nowa na tych samych bazach."""
        if self.a is not None and self.a._db:
            self.a._db.close()
        self.a = akt.Aktualizacje(self.tmp, self.stan / "raporty.db", zegar=lambda: self.teraz)
        app = FastAPI()
        sil = SimpleNamespace(db=self.db, hub=self.hub, rejestr=self.rejestr, czytnik=self.czytnik, dziala=lambda: self.dziala,
                              wykonaj_fn=self.wykonaj_fn)
        self.log = []
        akt.dolacz(app, archiwum=self.a, hub=self.hub, log=self.log.append, silnik=lambda: sil)
        self.c = TestClient(app)

    # ---- świat
    def raport(self, tekst, profil="jarvo-hacker", stem=None, ts=None, zadanie=None, zbierz=True, blad=False):
        ts = self.teraz - 60 if ts is None else ts
        stem = stem or f"r{ts:.0f}"
        zadanie = zadanie or RUTYNY[profil]
        p = self.tmp / "profiles" / profil / "cron" / "output" / zadanie / f"{stem}.md"
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(f"# Cron Job: {zadanie}\n\n## {'Error' if blad else 'Response'}\n\n{tekst}\n", encoding="utf-8")
        os.utime(p, (ts, ts))
        os.utime(p.parent, (ts, ts))
        if zbierz:
            self.a.zbierz()
        return f"{profil}/{zadanie}/{stem}"

    def napisz(self, tekst, profil="jarvo", ts=None):
        """Właściciel pisze w rozmowie agenta."""
        self.na_petli(lambda: self.db.dodaj_wpis(self.watek(profil), rodzaj="wlasciciel", tekst=tekst, at=ts or self.teraz))

    def watek(self, profil):
        return self.db.rozmowca(f"f:{profil}")["watek_id"]

    def wpisy(self, profil="jarvo-hacker"):
        return self.na_petli(lambda: [w for w in self.db.wpisy(self.watek(profil)) if w["rodzaj"] == "wlasciciel"])

    def przebiegi(self, profil="jarvo-hacker"):
        return self.na_petli(lambda: self.db.przebiegi_watku(self.watek(profil)))

    def skoncz(self, wynik, profil="jarvo-hacker", nr=-1, stan="gotowe"):
        """Agent kończy pracę nad wiadomością i odpisuje."""
        p = self.przebiegi(profil)[nr]
        mid = len(self.odpowiedzi) + 1
        self.odpowiedzi[mid] = wynik
        self.na_petli(lambda: self.db.zmien_przebieg(p["id"], stan=stan, user_msg_id=mid, sesja_id="s", zakonczony_at=self.teraz))
        self.a.zapisz_prace()
        self.a.karty_z_wynikow()

    def zasada(self, tekst, plik="wszyscy"):
        p = self.stan.parent / "knowledge" / "orzeczenia" / f"{plik}.md"
        p.parent.mkdir(parents=True, exist_ok=True)
        p.write_text(f"---\ntyp: orzeczenia\n---\n\n- 2026-12-01 · [{plik}] {tekst}\n", encoding="utf-8")

    # ---- model
    def redaguj(self, *odpowiedzi, sedzia=None, ostatnia=False):
        """Bieg redaktora; kolejne odpowiedzi modelu, ostatnia powtarza się przy poprawkach. Sędzia bez `sedzia` zostawia
        wszystko. Wyjątek w miejscu odpowiedzi to błąd dostawcy."""
        kolejka = list(odpowiedzi) or [PUSTO]

        def pytaj(system, tresc):
            self.pytania.append(tresc)
            if system == red.SYSTEM:
                o = kolejka.pop(0) if len(kolejka) > 1 else kolejka[0]
            else:
                o = sedzia or {"karty": [{"k": k, "zostaje": True} for k in re.findall(r"^(K\d+) · ", tresc, re.M)]}
            if callable(o):
                o = o()
            if isinstance(o, Exception):
                raise o
            return o if isinstance(o, str) else json.dumps(o)
        return self.a.redaguj(ostatnia, pytaj, self.log.append)

    # ---- panel
    def lista(self):
        return self.c.get("/aktualizacje").raise_for_status().json()

    def obejrzyj(self, karty):
        return self.c.post("/aktualizacje/obejrzane", json={"karty": [[k["id"], k["zmieniona"]] for k in karty]})

    def karty(self, grupa="wierzch"):
        return [k["tytul"]["pl"] for k in self.lista()[grupa]]

    def zmien(self, id_, **zmiana):
        return self.c.post(f"/aktualizacje/{id_}", json=zmiana)

    def odpowiedz(self, k, odp="tak", klucz="klucz-0001", pytania=None, tekst="Tak.", profil=None):
        pytania = pytania or [k["pytania"][0]["pl"]]
        cytat = "".join(f"> {p}\n" for p in pytania)
        znane = {q["pl"]: q for q in k["pytania"]}
        stan = [[znane.get(t, {}).get(x) for x in ("od", "en", "termin", "odp", "odp_at")] for t in pytania]
        return self.zmien(k["id"], akcja="odpowiedz", pytanie=pytania, widziane=stan, odp=odp, klucz=klucz, wiadomosc={
            "watek": self.watek(profil or k["profil"]),
            "tekst": f"> cytat z wcześniejszej rozmowy:\n> Aktualizacje: {k['tytul']['pl']}\n{cytat}\n{tekst}"})

    def krok(self, krok, koniec=False, dzien=None):
        return self.c.post("/aktualizacje/brief", json={"dzien": dzien, "krok": krok, "koniec": koniec})

    def brief(self, dzien="2026-12-24"):
        return self.c.get(f"/aktualizacje/brief/{dzien}").raise_for_status().json()


@pytest.fixture
def p(tmp_path):
    with ThreadPoolExecutor(max_workers=1) as petla:
        panel = Panel(tmp_path, petla)
        yield panel
        if panel.a._db:
            panel.a._db.close()
        panel.na_petli(panel.db.zamknij)


def decyzja(pytanie, zrodlo="W1", tytul=None, powod="platnosc", sprawa=None, rodzaj="decyzja", zdanie=None, **pola):
    return {"karty": [{"sprawa": sprawa, "rodzaj": rodzaj, "tytul": {"pl": tytul or pytanie, "en": tytul or pytanie},
                       "zdania": [{"pl": zdanie, "en": zdanie, "z": [zrodlo]}] if zdanie else [],
                       "pytania": [{"pl": pytanie, "en": pytanie, "z": [zrodlo], "powod": powod, **pola}] if pytanie else []}]}


HOSTING = "Zapłacić fakturę hostingu 49 zł?"


def z_faktura(p):
    """Karta z pytaniem o fakturę i jej numer."""
    p.raport(f"Hosting czeka na zapłatę.\n\nDo decyzji:\n1. {HOSTING}", "jarvo-web")
    p.redaguj(decyzja(HOSTING))
    k, = p.lista()["wierzch"]
    return k


# ------------------------------------------------------------------------------------------------- odpowiedź z karty
@pytest.mark.parametrize("awaria", ["zlec", "oglos_zlecenia", "karta"])
def test_odpowiedz_ponowiona_po_bledzie_idzie_do_agenta_raz(p, monkeypatch, awaria):
    k = z_faktura(p)

    def przerwij(*_a, **_k):
        raise sqlite3.OperationalError("database is locked")
    with monkeypatch.context() as m:
        m.setattr(*((bd, "zapisz_sprawe") if awaria == "karta" else (p.rejestr, awaria)), przerwij)
        r = p.odpowiedz(k)
        assert r.status_code == 503 and r.json()["blad"]["komunikat_en"]
    assert len(p.wpisy("jarvo-web")) == int(awaria != "zlec")          # przed zatwierdzeniem nic nie zostaje
    p.otworz()                                                       # po restarcie panelu ta sama odpowiedź
    for _ in range(3):
        r = p.odpowiedz(k)
        assert r.status_code == 200 and not r.json()["wierzch"]
    wpis, = p.wpisy("jarvo-web")
    praca, = p.przebiegi("jarvo-web")
    assert wpis["tekst"].endswith("\n\nTak.") and f"> {HOSTING}" in wpis["tekst"]
    assert (praca["wpis_id"], praca["agent"], praca["stan"]) == (wpis["id"], "jarvo-web", "kolejka")
    karta, = p.lista()["w_toku"]
    assert (karta["pytania"][0]["odp"], [x["stan"] for x in karta["prace"]]) == ("tak", ["czeka"])
    # ten sam klucz z inną treścią to nie powtórka
    assert p.odpowiedz(k, tekst="Nie.", odp="nie", klucz="klucz-0001").json()["blad"]["kod"] == "klucz_zajety"
    assert len(p.wpisy("jarvo-web")) == 1


@pytest.mark.parametrize("awaria", ["karta", "ogloszenie"])
def test_po_awarii_nowy_klucz_uzupelnia_karte_bez_nowej_pracy(p, monkeypatch, awaria):
    k = z_faktura(p)

    def przerwij(*_a, **_kw):
        raise sqlite3.OperationalError("blokada")

    with monkeypatch.context() as m:
        m.setattr(*((bd, "zapisz_sprawe") if awaria == "karta" else (p.rejestr, "oglos_zlecenia")), przerwij)
        assert p.odpowiedz(k).status_code == 503
    p.otworz()
    p.teraz += GODZ
    nadal, = p.lista()["wierzch"]
    sprzeczna = p.odpowiedz(nadal, odp="nie", tekst="Nie.", klucz="druga-karta")
    assert sprzeczna.status_code == 409 and sprzeczna.json()["blad"]["komunikat_en"]
    assert p.odpowiedz(nadal, klucz="ponowienie-z-telefonu").status_code == 200
    wpis, = p.wpisy("jarvo-web")
    praca, = p.przebiegi("jarvo-web")
    zapisana, = p.lista()["w_toku"]
    assert zapisana["pytania"][0]["odp"] == "tak"
    assert zapisana["praca"][0]["klucz"] == wpis["klucz"] == "klucz-0001" and praca["wpis_id"] == wpis["id"]


@pytest.mark.parametrize("druga", ["tak", "nie"])
def test_dwie_karty_jedno_zlecenie_nawet_z_roznymi_kluczami(p, druga):
    k = z_faktura(p)
    with ThreadPoolExecutor(max_workers=2) as watki:
        proby = [watki.submit(p.odpowiedz, k, odp=odp, tekst=odp + ".", klucz=f"z-telefonu-{n}")
                 for n, odp in enumerate(("tak", druga))]
        kody = sorted(r.result().status_code for r in proby)
    assert kody in ([200, 409], [200, 200]) and (druga == "tak" or kody == [200, 409])
    wpis, = p.wpisy("jarvo-web")
    praca, = p.przebiegi("jarvo-web")
    zapisana, = p.lista()["w_toku"]
    assert praca["wpis_id"] == wpis["id"]
    assert zapisana["pytania"][0]["odp"] == wpis["dane"]["wlasne"]
    assert len(zapisana["praca"]) == 1


def test_odpowiedz_nie_idzie_do_innego_agenta_ani_po_terminie(p):
    k = z_faktura(p)
    assert p.odpowiedz(k, profil="jarvo-hacker").status_code == 409
    with p.a._lock, p.a._baza() as db:
        s, = bd.sprawy(db, 0)
        s["karta"]["pytania"][0]["termin"] = p.teraz + 10
        bd.zapisz_sprawe(db, s)
    k, = p.lista()["wierzch"]
    p.teraz += 11
    assert p.odpowiedz(k).status_code == 409
    for profil in ("jarvo-hacker", "jarvo-web"):
        assert not p.wpisy(profil) and not p.przebiegi(profil)


def test_wersja_pytania_chroni_takze_przed_zmiana_tylko_po_angielsku(p):
    k = z_faktura(p)
    with p.a._lock, p.a._baza() as db:
        s, = bd.sprawy(db, 0)
        s["karta"]["pytania"][0]["en"] = "Use the other plan?"
        bd.zapisz_sprawe(db, s)
    assert p.odpowiedz(k).status_code == 409
    assert not p.wpisy("jarvo-web") and not p.przebiegi("jarvo-web")


def test_odpowiedz_trafia_do_pytania_ktore_widzial(p):
    k = z_faktura(p)
    p.teraz += GODZ
    p.raport("Hosting podrożał.\n\nDo decyzji:\n1. Zapłacić fakturę hostingu 490 zł?", "jarvo-web")
    p.redaguj(decyzja("Zapłacić fakturę hostingu 490 zł?", sprawa=k["id"]))
    r = p.odpowiedz(k)                                               # w przeglądarce stoi jeszcze 49 zł
    assert (r.status_code, r.json()["blad"]["kod"]) == (409, "inne_pytanie") and "nie poszła" in r.json()["blad"]["komunikat"]
    assert not p.wpisy("jarvo-web")
    nowa, = p.lista()["wierzch"]
    assert [(x["pl"], x["odp"]) for x in nowa["pytania"]] == [("Zapłacić fakturę hostingu 490 zł?", None)]


def test_zmiana_karty_po_wyslaniu_mowi_ze_odpowiedz_doszla(p, monkeypatch):
    k, prawdziwa = z_faktura(p), akt.Aktualizacje.zmien_sprawe

    def w_miedzyczasie(self, id_, zmiana):
        with self._lock, self._baza() as db:
            s = bd.sprawy(db, 0.0)[0]
            s["karta"]["pytania"][0].update(pl="Zapłacić 490 zł?", en="Pay 490?")
            bd.zapisz_sprawe(db, s)
        return prawdziwa(self, id_, zmiana)
    monkeypatch.setattr(akt.Aktualizacje, "zmien_sprawe", w_miedzyczasie)
    for _ in range(2):                                               # ponowienie nie wysyła drugi raz i mówi to samo
        r = p.odpowiedz(k)
        assert r.status_code == 409 and "jest w rozmowie z agentem" in r.json()["blad"]["komunikat"]
    assert len(p.wpisy("jarvo-web")) == 1


@pytest.mark.parametrize("przywroc", [False, True])
@pytest.mark.parametrize("odp,tekst", [("tak", "Tak."), ("nie", "No.")])
def test_ponowna_decyzja_po_cofnieciu_to_nowa_praca(p, przywroc, odp, tekst):
    k = z_faktura(p)
    p.odpowiedz(k).raise_for_status()
    if przywroc:
        p.teraz += red.PRACA_ZYJE_S + 1
        p.zmien(k["id"], akcja="przywroc").raise_for_status()
    else:
        p.zmien(k["id"], akcja="odpowiedz", pytanie=[HOSTING], odp=None).raise_for_status()
    p.otworz()
    lista = p.lista()
    otwarta, = lista["wierzch"] + lista["dawno"]
    for _ in range(2):
        p.odpowiedz(otwarta, odp=odp, tekst=tekst, klucz="klucz-0002").raise_for_status()
    ponowna, = p.lista()["w_toku"]
    assert ponowna["pytania"][0]["odp"] == odp
    wpisy = p.wpisy("jarvo-web")
    assert [w["dane"]["wlasne"] for w in wpisy] == ["tak", odp]
    assert [x["klucz"] for x in ponowna["praca"]] == [w["klucz"] for w in wpisy] == ["klucz-0001", "klucz-0002"]
    assert sorted(x["wpis_id"] for x in p.przebiegi("jarvo-web")) == sorted(w["id"] for w in wpisy)


def test_napraw_to_po_przywroceniu_ponawia_prace(p):
    p.raport("Skrypt kopii nie działa od rana.", "jarvo-web", blad=True)
    p.redaguj(decyzja(None, rodzaj="zepsute", tytul="Kopia zapasowa nie działa", zdanie="Skrypt kopii nie działa od rana."))
    k, = p.lista()["wierzch"]
    w = {"watek": p.watek("jarvo-web"), "tekst": "Fix it."}
    p.zmien(k["id"], akcja="zalatwione", klucz="napraw-01", wiadomosc=w).raise_for_status()
    p.teraz += red.PRACA_ZYJE_S + 1
    p.zmien(k["id"], akcja="przywroc").raise_for_status()
    for _ in range(2):
        p.zmien(k["id"], akcja="zalatwione", klucz="napraw-02", wiadomosc=w).raise_for_status()
    karta, = p.lista()["w_toku"]
    assert [x["klucz"] for x in karta["praca"]] == ["napraw-01", "napraw-02"]
    assert [x["tekst"] for x in p.wpisy("jarvo-web")] == ["Fix it.", "Fix it."]
    assert len(p.przebiegi("jarvo-web")) == 2


def test_cofnij_odloz_i_wroc_na_liste(p):
    k = z_faktura(p)
    p.zmien(k["id"], akcja="odpowiedz", pytanie=[HOSTING], odp="nie").raise_for_status()
    assert not p.lista()["wierzch"]
    p.zmien(k["id"], akcja="odpowiedz", pytanie=[HOSTING], odp=None).raise_for_status()
    assert p.lista()["wierzch"][0]["pytania"][0]["odp"] is None
    p.zmien(k["id"], akcja="odloz", do=czas(7, 25)).raise_for_status()
    assert (len(p.lista()["odlozone"]), p.lista()["wierzch"]) == (1, [])
    p.teraz = czas(7.5, 25)
    assert len(p.lista()["wierzch"]) == 1                            # sama wraca rano
    p.zmien(k["id"], akcja="odloz", do=None).raise_for_status()
    p.zmien(k["id"], akcja="przywroc").raise_for_status()
    assert len(p.lista()["wierzch"]) == 1
    p.zmien(k["id"], akcja="wycisz").raise_for_status()
    p.raport("Pojawiła się nowa sprawa.", "jarvo-web")
    p.redaguj(PUSTO)
    assert "jarvo-web: " + HOSTING in p.pytania[0] or any("jarvo-web: " + HOSTING in t for t in p.pytania)
    p.zmien(k["id"], akcja="przywroc").raise_for_status()
    assert p.lista()["wierzch"][0]["pytania"][0]["odp"] is None and not p.a._baza().execute("SELECT * FROM wyciszone").fetchall()


@pytest.mark.parametrize("cialo", [
    b"", b"[]", b"nie json", b'{"akcja": "usun"}', b'{"akcja": "odpowiedz", "pytanie": "x", "odp": "tak"}',
    b'{"akcja": "odpowiedz", "pytanie": ["x"], "odp": " "}', b'{"akcja": "odloz", "do": "jutro"}', b'{"akcja": "odloz", "do": 1e999}',
    b'{"akcja": "odloz", "do": true}', b'{"akcja": "zalatwione", "klucz": "klucz-0001"}',
    b'{"akcja": "odloz", "klucz": "klucz-0001", "wiadomosc": {"watek": "w", "tekst": "x"}}'])
def test_zle_dane_nie_zmieniaja_karty(p, cialo):
    k = z_faktura(p)
    assert p.c.post(f"/aktualizacje/{k['id']}", content=cialo).status_code == 422
    assert len(p.lista()["wierzch"]) == 1 and not p.wpisy("jarvo-web")


@pytest.mark.parametrize("odp, wiadomosc", [
    ("nie", {"tekst": "> Pytanie\n\nTak."}), ("tak", {"tekst": "> Question\n\nNo."}),
    ("Gdańsk", {"cytat": "> City?\nNot a quote\n\n"}),
    ("Gdańsk", {"cytat": "> City?\n\n", "tekst": "Kraków"}), ("x" * 4001, {"cytat": "> City?\n\n"}),
])
def test_decyzja_nie_moze_roznic_sie_od_wiadomosci(p, odp, wiadomosc):
    k = z_faktura(p)
    r = p.zmien(k["id"], akcja="odpowiedz", pytanie=[HOSTING], odp=odp, klucz="klucz-pytanie",
                wiadomosc={"watek": p.watek("jarvo-web"), **wiadomosc})
    assert r.status_code == 422 and not p.wpisy("jarvo-web") and not p.przebiegi("jarvo-web")
    assert p.lista()["wierzch"][0]["pytania"][0]["odp"] is None


def test_brak_sprawy_rozmowy_silnika_i_obca_strona(p):
    k = z_faktura(p)
    assert p.zmien(999, akcja="zalatwione").status_code == 404 and p.c.get("/aktualizacje/999/wpisy").status_code == 404
    zla = dict(akcja="odpowiedz", pytanie=[HOSTING], odp="tak", klucz="klucz-0002", wiadomosc={"watek": "w_brak", "tekst": "> Hosting\n\nTak."})
    assert p.zmien(k["id"], **zla).status_code == 404 and len(p.lista()["wierzch"]) == 1
    p.dziala = False
    assert p.odpowiedz(k).json()["blad"]["kod"] == "silnik" and len(p.lista()["wierzch"]) == 1
    for trasa in ("", f"/{k['id']}/wpisy", "/brief/2026-12-24"):
        assert p.c.get("/aktualizacje" + trasa, headers={"Sec-Fetch-Site": "cross-site"}).status_code == 403
    assert p.c.post("/aktualizacje/brief", json={"krok": "1"}).status_code == 422 and p.krok(0, dzien="2026-01-01").status_code == 404


def test_karta_pokazuje_prace_i_wynik_az_do_przeczytania(p):
    k = z_faktura(p)
    p.odpowiedz(k).raise_for_status()
    p.teraz += 600
    p.skoncz("Zapłaciłem, potwierdzenie jest w skrzynce.", "jarvo-web")
    praca = p.lista()["w_toku"][0]["prace"][-1]
    assert (praca["stan"], praca["kto"], praca["wynik"]) == ("gotowe", "jarvo-web", "Zapłaciłem, potwierdzenie jest w skrzynce.")
    p.odpowiedzi.clear()                                             # sesja agenta zniknęła, wynik nie
    p.otworz()
    p.zmien(k["id"], akcja="zalatwione").raise_for_status()
    l = p.lista()
    assert not l["w_toku"] and [x["id"] for x in l["zalatwione"]] == [k["id"]]
    # „Napraw to” zleca naprawę i zostawia kartę z pracą
    p.raport("Skrypt kopii nie działa od rana.", "jarvo-web", blad=True)
    p.redaguj(decyzja(None, rodzaj="zepsute", tytul="Kopia zapasowa nie działa", zdanie="Skrypt kopii nie działa od rana."))
    zepsuta, = p.lista()["wierzch"]
    p.zmien(zepsuta["id"], akcja="zalatwione", klucz="klucz-0009",
            wiadomosc={"watek": p.watek("jarvo-web"), "tekst": "Napraw to."}).raise_for_status()
    assert [x["id"] for x in p.lista()["w_toku"]] == [zepsuta["id"]] and len(p.wpisy("jarvo-web")) == 2


def test_odpowiedz_w_czasie_pracy_modelu_zostaje(p):
    k = z_faktura(p)
    p.teraz += GODZ
    rid = p.raport("Hosting dalej czeka.\n\nDo decyzji:\n1. Zapłacić fakturę hostingu 59 zł?", "jarvo-web")

    def odpowiada():
        if not p.wpisy("jarvo-web"):
            p.odpowiedz(k, odp="nie", tekst="Nie.").raise_for_status()
        return decyzja("Zapłacić fakturę hostingu 59 zł?", sprawa=k["id"])
    p.redaguj(odpowiada)
    karta, = p.lista()["w_toku"]
    assert (karta["pytania"][0]["pl"], karta["pytania"][0]["odp"]) == (HOSTING, "nie")
    assert p.a.czeka() is not None                                   # nowy raport czeka na następny bieg
    p.redaguj(decyzja("Zapłacić fakturę hostingu 59 zł?", sprawa=k["id"]))
    nowa, = p.lista()["wierzch"]
    assert [x["odp"] for x in nowa["pytania"]] == [None] and rid in [w["id"] for w in nowa["wpisy"]]


# ------------------------------------------------------------------------------------------------- redaktor
def test_powtorzony_raport_nie_budzi_modelu_a_nowa_kwota_tak(p):
    z_faktura(p)
    ile = len(p.pytania)
    for i in range(3):
        p.teraz += GODZ
        p.raport(f"Hosting czeka na zapłatę.\n\nDo decyzji:\n1. {HOSTING}", "jarvo-web")
        assert p.redaguj(AssertionError("model nie powinien być pytany")) is None
    assert len(p.pytania) == ile and p.lista()["dzis"] == {"wpisy": 4, "powtorki": 3}
    p.teraz += GODZ
    p.raport("Hosting czeka na zapłatę.\n\nDo decyzji:\n1. Zapłacić fakturę hostingu 49 EUR?", "jarvo-web")
    k = p.lista()["wierzch"][0]
    p.redaguj(decyzja("Zapłacić fakturę hostingu 49 EUR?", sprawa=k["id"]))
    assert [x["pl"] for x in p.lista()["wierzch"][0]["pytania"]] == ["Zapłacić fakturę hostingu 49 EUR?"]


@pytest.mark.parametrize("tekst", ["Czy wypełnić formularz zgłoszenia Orion?", "Should I fill out the Orion form?"])
@pytest.mark.parametrize("zgodni", [True, False])
def test_brief_dopiero_spojne_oceny_przekazuja_pytanie_agenta(p, tekst, zgodni):
    p.zasada("Nie pytaj o wypełnianie formularzy zgłoszeniowych.")
    p.raport("Do decyzji:\n1. " + tekst)
    oceny = []

    def ocen():
        oceny.append(tekst)
        do_agenta = zgodni or len(oceny) == 1
        return {"karty": [{"k": "K1", "zostaje": True, "pytania": [
            {"p": "P1", "werdykt": "agent" if do_agenta else "jego", "z": ["Z1"]}]}]}

    p.redaguj(decyzja(tekst, powod="cel"), sedzia=ocen)
    prace = p.a.do_wyslania()
    widac = [q["pl"] for k in p.lista()["wierzch"] for q in k["pytania"]]
    assert len(oceny) == 2
    if zgodni:
        assert not widac and len(prace) == 1 and prace[0]["agent"] == "jarvo-hacker" and tekst in prace[0]["tekst"]
    else:
        assert widac == [tekst] and not prace


@pytest.mark.parametrize("tekst, godzina", [("Orion: submit today by 5pm?", 17), ("Orion: submit by midnight?", 23),
                                          ("Orion: zapłacić do północy?", 23), ("Orion: zapłacić do 17:00?", 17)])
def test_brief_termin_na_karcie_modelu_bez_daty(p, tekst, godzina):
    p.teraz = czas(8)
    p.raport("Do decyzji:\n1. " + tekst, ts=czas(7))
    p.redaguj(decyzja(tekst, powod="cel"))
    termin = czas(godzina) + (59 * 60 if godzina == 23 else 0)
    k, = p.lista()["wierzch"]
    assert k["pytania"][0]["termin"] == termin
    p.teraz = termin + 1
    assert not p.lista()["wierzch"]


def test_pytanie_o_zaplate_czeka_choc_model_i_sedzia_chca_je_zdjac(p):
    k = z_faktura(p)
    for i in range(3):
        p.teraz += GODZ
        p.raport(f"Nowa oferta numer {i} dla Piekarni.\n\nDo decyzji:\n1. Wysłać ofertę {i} do Piekarni przez Allegro?", "jarvo-web")
        p.redaguj({**decyzja(f"Wysłać ofertę {i} do Piekarni przez Allegro?", sprawa=k["id"], powod="nieodwracalne"),
                   "zamknij": []},
                  sedzia={"karty": [{"k": "K1", "zostaje": False, "z": ["W1"], "powod": "nieaktualne", "pytania": [
                      {"p": f"P{n}", "werdykt": "nieaktualne", "z": ["W1"]} for n in range(1, 6)]}]})
        assert HOSTING in [x["pl"] for g in ("wierzch", "dawno") for c in p.lista()[g] for x in c["pytania"]], i
    # po odpowiedzi już nie wraca
    k = next(c for c in p.lista()["wierzch"] if any(x["pl"] == HOSTING for x in c["pytania"]))
    p.odpowiedz(k, pytania=[HOSTING]).raise_for_status()
    p.teraz += GODZ
    p.raport(f"Bez zmian w sklepie.\n\nDo decyzji:\n1. {HOSTING}", "jarvo-web")
    p.redaguj(decyzja(HOSTING))
    assert HOSTING not in [x["pl"] for c in p.lista()["wierzch"] for x in c["pytania"] if x["odp"] is None]


@pytest.mark.parametrize("blad", [RuntimeError("limit"), "nie json", {"karty": 5}])
def test_awaria_modelu_odklada_bieg_a_potem_daje_karty_slowami_agenta(p, blad):
    p.raport(f"SEDNO: Hosting czeka.\n\nDo decyzji:\n1. {HOSTING}\n2. Backup zrobiony w nocy.", "jarvo-web")
    p.raport("Traceback: KeyError", "jarvo-hacker", blad=True)
    assert p.redaguj(blad) and not p.lista()["wierzch"] and p.a.czeka()
    assert p.redaguj(blad, ostatnia=True)
    l = {k["rodzaj"]: k for k in p.lista()["wierzch"]}
    assert set(l) == {"decyzja", "zepsute"} and [x["pl"] for x in l["decyzja"]["pytania"]] == [HOSTING]
    assert p.a.czeka() is None and p.odpowiedz(l["decyzja"]).status_code == 200


def test_awaria_sedziego_nie_przepuszcza_ani_nie_gubi(p):
    p.raport(f"Do decyzji:\n1. {HOSTING}", "jarvo-web")
    assert p.redaguj(decyzja(HOSTING), sedzia="nie json") and not p.lista()["wierzch"]
    assert p.redaguj(decyzja(HOSTING), sedzia=RuntimeError("limit"), ostatnia=True)
    assert [x["pl"] for x in p.lista()["wierzch"][0]["pytania"]] == [HOSTING]


@pytest.mark.parametrize("slowa", ["Odpuszczamy OOBE", "let's not do the OOBE contest"])
def test_dopisek_po_awarii_sedziego_czeka_do_udanej_oceny(p, slowa):
    z_faktura(p)
    portfel = "OOBE: fundujemy portfel agenta 20 USDC?"
    p.raport("Do decyzji:\n1. " + portfel)
    p.redaguj(decyzja(portfel))
    assert set(p.karty()) == {HOSTING, portfel}
    p.teraz += 60
    p.napisz(slowa)
    p.teraz += akt.CISZA_S
    assert p.redaguj(sedzia=RuntimeError("limit"))
    assert p.redaguj(sedzia="nie json", ostatnia=True)
    p.otworz()
    assert p.a.czeka()
    assert p.redaguj() is None
    assert p.karty() == [HOSTING] and p.a.czeka() is None


def test_surowy_raport_nie_przywraca_odpuszczonej_sprawy(p):
    p.napisz("Odpuszczamy OOBE")
    p.teraz += 60
    p.raport("Do decyzji:\n1. OOBE: fundujemy portfel agenta 20 USDC?")
    assert p.redaguj(RuntimeError("limit"), ostatnia=True)
    assert not p.karty() and not p.a.czeka()


@pytest.mark.parametrize("zasada,slowa,pyta", [
    ("Robisz bez pytania wszystko oprócz płatności.", "Odpuszczamy OOBE", "Czy zapisać nas na Sarvam?"),
    ("Do everything without asking, except payments.", "let's not do the OOBE contest", "Should Hacker sign us up for Sarvam?")])
def test_zasada_i_slowa_wlasciciela_po_polsku_i_angielsku(p, zasada, slowa, pyta):
    """Co rozstrzyga jego zasada, wraca do agenta jako jedno polecenie; o płatność pyta jego, a odpuszczona sprawa schodzi bez
    nowego raportu."""
    p.zasada(zasada)
    p.raport(f"Do decyzji:\n1. {pyta}\n2. OOBE: fundujemy portfel agenta 20 USDC?")
    portfel = "OOBE: fundujemy portfel agenta 20 USDC?"
    karty = decyzja(portfel)
    karty["karty"][0]["pytania"].append({"pl": pyta, "en": pyta, "z": ["W1"], "powod": "zapis"})
    p.redaguj(karty)
    assert [x["pl"] for x in p.lista()["wierzch"][0]["pytania"]] == [portfel]
    polecenie, = p.a.do_wyslania()
    assert polecenie["agent"] == "jarvo-hacker" and pyta in polecenie["tekst"] and zasada in polecenie["tekst"]
    assert "20 USDC" not in polecenie["tekst"] and "WYNIK 1:" in polecenie["tekst"] and "RESULT 1:" in polecenie["tekst"]
    p.teraz += GODZ
    p.napisz("Cancel my meeting, OOBE comes first")
    p.redaguj(PUSTO)
    assert len(p.lista()["wierzch"]) == 1
    p.teraz += GODZ
    p.napisz(slowa)
    assert p.a.czeka()
    p.redaguj(PUSTO)
    assert not p.lista()["wierzch"] and not p.lista()["dawno"]


@pytest.mark.parametrize("slowa", ["Odpuszczamy OOBE", "let's not do the OOBE contest"])
@pytest.mark.parametrize("tryb", [{"probna": True}, {"czat": True}, {"rodzaj": "test"}])
def test_prywatne_slowa_nie_zamykaja_sprawy_w_gazecie(p, slowa, tryb):
    pytanie = "OOBE: fundujemy portfel agenta 20 USDC?"
    p.raport(f"Do decyzji:\n1. {pytanie}")
    p.redaguj(decyzja(pytanie))
    assert p.karty() == [pytanie]
    p.teraz += GODZ

    def napisz():
        wid = p.db.utworz_watek(**tryb)["id"]
        p.db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst=slowa, at=p.teraz)

    p.na_petli(napisz)
    p.redaguj(PUSTO)
    p.otworz()
    assert p.karty() == [pytanie]
    p.teraz += GODZ
    p.napisz(slowa)
    p.redaguj(PUSTO)
    assert not p.karty()


@pytest.mark.parametrize("temat", ["Przygotowanie materiałów piekarni", "Preparing bakery materials"])
def test_redaktor_nie_dostaje_tresci_proby_ani_nazwy_jej_zadania(p, temat):
    def napisz():
        wid = p.db.utworz_watek(probna=True)["id"]
        p.db.dodaj_wpis(wid, rodzaj="wlasciciel", tekst=f"{temat} POLEPROBY", at=p.teraz)

    p.na_petli(napisz)
    p.napisz(f"{temat} WIADOMOSCDOFLOTY")
    db = sqlite3.connect(p.tmp / "kanban.db")
    try:
        db.execute("CREATE TABLE tasks(title TEXT, assignee TEXT, status TEXT, created_at REAL, completed_at REAL, session_id TEXT)")
        db.executemany("INSERT INTO tasks VALUES (?, 'jarvo-web', 'running', ?, NULL, ?)",
                       [(f"{temat} WAŻNEZADANIE", p.teraz - 1, None),
                        *[(f"{temat} KARTAPROBY", p.teraz, f"jarvo_wp_{i}_jarvo") for i in range(400)]])
        db.commit()
    finally:
        db.close()
    p.raport(f"{temat}: gotowa propozycja oferty dla klienta.")
    p.redaguj(PUSTO)
    wejscie = "\n".join(p.pytania)
    assert "WIADOMOSCDOFLOTY" in wejscie and "WAŻNEZADANIE" in wejscie
    assert "POLEPROBY" not in wejscie and "KARTAPROBY" not in wejscie


def test_model_poprawia_to_co_wytknal_mu_kod(p):
    p.raport(f"Do decyzji:\n1. {HOSTING}", "jarvo-web")
    p.redaguj(PUSTO, decyzja(HOSTING))
    assert "POPRAW W NIEJ" in p.pytania[1] and HOSTING in p.pytania[1].split("POPRAW W NIEJ")[1]
    assert p.karty() == [HOSTING]


@pytest.mark.parametrize("pytanie", [HOSTING, "Should we fund the OOBE wallet with 20 USDC by 11:59 PM?"])
def test_pytanie_o_zaplate_stoi_od_razu_choc_model_uparcie_je_pomija(p, pytanie):
    p.raport("SEDNO: Dzień dobry.", "jarvo")
    p.redaguj(PUSTO)
    p.teraz = czas(9)
    p.a.zapisz_brief()
    p.krok(0).raise_for_status()                                     # brief rozpoczęty, więc nowe pytania zbiera już tylko redaktor
    p.teraz = czas(12)
    p.raport(f"Do decyzji:\n1. {pytanie}\n2. Opublikować wpis na blogu?", "jarvo-web")
    p.redaguj(PUSTO)
    p.teraz = czas(13)
    p.raport(f"Bez zmian.\n\nDo decyzji:\n1. {pytanie}", "jarvo-web")
    p.redaguj(PUSTO)
    with p.a._lock:
        pytania = [x for s in bd.sprawy(p.a._baza(), 0.0) for x in s["karta"]["pytania"]]
    assert [(x["pl"], x["powod"]) for x in pytania] == [(pytanie, "platnosc")]


@pytest.mark.parametrize("stare,nowe", [
    ("OOBE: fundujemy portfel 20 USDC?", "OOBE: fundujemy portfel 200 USDC?"),
    ("Should we pay Hetzner 49 PLN?", "Should we pay Hetzner 49 EUR?"),
    ("Zapłacić 5 zł?", "Zapłacić 5 tys. zł?"),
    ("Should we pay Hetzner by 17:00?", "Should we pay Hetzner by 18:00?")])
def test_zmienione_warunki_wracaja_bez_pomocy_modelu(p, stare, nowe):
    p.raport("Do decyzji:\n1. " + stare)
    p.redaguj(decyzja(stare))
    k, = p.lista()["wierzch"]
    p.odpowiedz(k, odp="nie", tekst="Nie.").raise_for_status()
    p.teraz += GODZ
    p.raport("Do decyzji:\n1. " + nowe)
    p.redaguj(PUSTO)
    p.otworz()
    assert [q["pl"] for k in p.lista()["wierzch"] for q in k["pytania"] if not q["odp"]] == [nowe]
    assert len(p.wpisy()) == 1 and not p.a.do_wyslania()


@pytest.mark.parametrize("tresc", ["Czy złożyć wniosek do urzędu?", "Should I sign the contract?",
                                    "Should I create an account with identity verification?",
                                    "Should I submit the official application to the tax office?",
                                    "Should I enter Polish nationality and no visa?"])
def test_pytanie_osobiste_zostaje_mimo_pominiecia_i_werdyktu_modelu(p, tresc):
    p.zasada("Do everything without asking, except payments.")
    p.raport("Do decyzji:\n1. " + tresc)
    p.redaguj(PUSTO, sedzia={"karty": [{"k": "K1", "zostaje": False, "z": ["W1"],
                "pytania": [{"p": "P1", "werdykt": "agent", "z": ["Z1"]}]}]})
    assert [q["pl"] for k in p.lista()["wierzch"] for q in k["pytania"]] == [tresc]
    assert not p.a.do_wyslania()


def test_najwyzej_siedem_na_wierzchu_i_licznik_nowych(p):
    pytania = ["Kupić domenę Piekarni za 90 zł?", "Opłacić reklamy na Facebooku 200 zł?", "Zapłacić księgowej Nowak 300 zł?",
               "Przedłużyć licencję Photoshopa za 80 zł?", "Zamówić ulotki w drukarni Orzeł za 500 zł?", "Zasilić portfel OOBE kwotą 20 USDC?",
               "Wynająć stoisko na targach Poznań za 900 zł?", "Kupić mikrofon Rode za 700 zł?", "Opłacić składkę ZUS 1600 zł?"]
    for i, pytanie in enumerate(pytania):
        p.raport(f"Do decyzji:\n1. {pytanie}", f"jarvo-a{i}", zadanie="raport")
        p.redaguj(decyzja(pytanie))
        p.teraz += 60
    l = p.lista()
    assert (len(l["wierzch"]), len(l["dawno"])) == (7, 2)            # reszta nie ginie, stoi niżej
    assert p.c.get("/raporty").json()["nieprzeczytane"] == 7
    assert p.obejrzyj(l["wierzch"]).json()["nieprzeczytane"] == 0 and not any(k["nowa"] for k in p.lista()["wierzch"])
    assert all(k["nowa"] for k in p.lista()["dawno"])


def test_spoznione_obejrzane_nie_wycisza_nowego_pytania(p):
    k = z_faktura(p)
    p.teraz += 60
    drugie = "Czy wysłać ofertę do piekarni?"
    p.raport(f"Do decyzji:\n1. {drugie}", "jarvo-hacker")
    p.redaguj(decyzja(drugie))
    assert p.c.get("/raporty").json()["nieprzeczytane"] == 2
    for _ in range(2):
        assert p.obejrzyj([k]).json()["nieprzeczytane"] == 1
    nowa, = [s for s in p.lista()["wierzch"] if s["nowa"]]
    assert nowa["pytania"][0]["pl"] == drugie
    assert p.obejrzyj([{**nowa, "zmieniona": nowa["zmieniona"] - 1}]).json()["nieprzeczytane"] == 1
    for bledne in (None, [[]], [[True, 1]], [[1, "wczoraj"]], [[2**75, 1]]):
        assert p.c.post("/aktualizacje/obejrzane", json={"karty": bledne}).status_code == 422
    assert p.obejrzyj([nowa]).json()["nieprzeczytane"] == 0


# ------------------------------------------------------------------------------------------------- polecenia dla agentów
def polecenie(p, *pytania, profil="jarvo-hacker"):
    """Zlecone agentowi według zasady i wysłane do jego rozmowy; zwraca klucz."""
    ile = len(p.wpisy(profil))
    p.zasada("Robisz bez pytania wszystko oprócz płatności.")
    p.raport("Do decyzji:\n" + "\n".join(f"{i}. {t}" for i, t in enumerate(pytania, 1)), profil)
    p.redaguj({"karty": [], "zlecenia": [{"pytanie": t, "z": ["W1"], "zasada": "Z1"} for t in pytania]})
    x, = p.a.do_wyslania()
    sil = SimpleNamespace(db=p.db, hub=p.hub, rejestr=p.rejestr)
    for _ in range(2):                                               # ponowione po awarii przed zapisem „wysłane”
        p.na_petli(lambda: akt.przekaz(sil, None, x["tekst"], x["klucz"], agent=x["agent"]))
    p.a.wyslane(x)
    assert not p.a.do_wyslania() and len(p.wpisy(profil)) == ile + 1
    return x["klucz"]


def test_przerwana_wysylka_nie_dolacza_nastepnych_pytan_do_wyslanej_wiadomosci(p):
    def dodaj(*pytania):
        p.raport("Do decyzji:\n" + "\n".join(f"{i}. {t}" for i, t in enumerate(pytania, 1)))
        p.redaguj({"karty": [], "zlecenia": [{"pytanie": t, "z": ["W1"], "zasada": "Z1"} for t in pytania]})

    def wyslij(x):
        p.na_petli(lambda: akt.przekaz(p, None, x["tekst"], x["klucz"], agent=x["agent"]))

    p.zasada("Robisz bez pytania wszystko oprócz płatności.")
    dodaj("Czy zapisać nas na Sarvam Challenge?", "Czy zapisać nas na FrontierOR Challenge?")
    pierwsze, = p.a.do_wyslania()
    wyslij(pierwsze)
    p.otworz()  # bez wyslane()
    p.teraz += 60
    dodaj("Czy wypełnić formularz AI4Life?")
    petla = akt.Petla(p.a, pytaj=None, wyslij=wyslij, gotowe=lambda: None, log=p.log.append)
    for _ in range(3):
        petla.krok()
    assert not p.a.do_wyslania()
    stare, nowe = p.wpisy()
    assert "Sarvam" in stare["tekst"] and "FrontierOR" in stare["tekst"] and "AI4Life" not in stare["tekst"]
    assert "AI4Life" in nowe["tekst"] and "Sarvam" not in nowe["tekst"]
    assert len(p.przebiegi()) == 2
    zlecone = bd.zlecone(p.a._baza(), 0, p.teraz)
    assert [(z["klucz"], z["nr"]) for z in zlecone] == [(stare["klucz"], 1), (stare["klucz"], 2), (nowe["klucz"], 1)]


def test_niedokonczona_sprawa_wraca_z_terminem_i_schodzi_po_udanej_probie(p):
    polecenie(p, "Czy wypełnić formularz AI4Life?")
    p.teraz += GODZ
    p.skoncz("AI4Life: formularz zatrzymała obrazkowa reCAPTCHA. Termin 27.12 23:59 SGT = 17:59 CET.\n\n"
             "WYNIK 1: czeka na właściciela | kliknij obrazki | 2026-12-27 16:59")
    k, = p.lista()["wierzch"]
    assert (k["rodzaj"], k["pytania"][0]["powod"], k["pytania"][0]["termin"]) == ("decyzja", "reka", czas(16 + 59 / 60, 27))
    assert k["zdania"][0]["pl"] == "kliknij obrazki" and "jeszcze nieskończone" in k["tytul"]["pl"]
    assert not p.a.karty_z_wynikow()                                 # ta sama odpowiedź nie robi drugiej karty
    # redaktor dopisał na kartę prośbę o płatność: po zamknięciu kroku ona dalej czeka
    with p.a._lock, p.a._baza() as db:
        s = bd.sprawy(db, 0.0)[0]
        s["karta"]["pytania"].append(red.nowe_pytanie({"pl": HOSTING, "en": HOSTING}, powod="platnosc", od=p.teraz + 5))
        bd.zapisz_sprawe(db, s)
    p.teraz += GODZ
    polecenie(p, "Czy ponowić zgłoszenie AI4Life?")
    p.skoncz("WYNIK 1: zrobione")
    k, = p.lista()["wierzch"]
    assert [x["pl"] for x in k["pytania"]] == [HOSTING]
    assert [z["los"]["stan"] for z in p.lista()["zlecone"]][:1] == ["zamkniete"]


def test_lista_polecen_bierze_wynik_tury_dopisku_i_nie_miesza_go_z_archiwum(p):
    with p.a._baza() as db:
        for i in range(3):
            db.execute('INSERT INTO zlecenia(profil,pytanie,zasada,at,klucz,wyslane) VALUES(?,?,?,?,?,?)',
                       ('jarvo-web', ['Opisać tramwaj?', 'Wysłać obraz?', 'Odpisać?'][i], 'z', p.teraz-i, f'akt-{i}', p.teraz))
        db.execute("INSERT INTO prace VALUES ('akt-1',?)", (json.dumps({'stan':'blad','kto':'jarvo-web','wynik':'Brak danych.'}),))
    def dopisek():
        wid = p.watek('jarvo-web')
        w = p.db.dodaj_wpis(wid, rodzaj='wlasciciel', tekst='Tramwaj', klucz='akt-0')
        rodzic = p.db.dodaj_przebieg(watek_id=wid, agent='jarvo-web', lancuch_id='inny', stan='pracuje')
        p.db.dodaj_przebieg(watek_id=wid, wpis_id=w['id'], agent='jarvo-web', dopisany_do=rodzic['id'], stan='wlaczony')
    p.na_petli(dopisek)
    assert [z['praca']['stan'] for z in p.lista()['zlecone']] == ['pracuje', 'blad', 'czeka']


def test_dwa_kroki_jednego_polecenia_maja_osobne_przyciski(p):
    polecenie(p, "Czy zapisać nas na Sarvam Challenge?", "Czy zapisać nas na FrontierOR Challenge?")
    p.skoncz("Zrobiłem, co mogłem.\n\nWYNIK 1: czeka na właściciela | potwierdź mail od Sarvam | 2026-12-26 18:00\n"
             "WYNIK 2: nie udało się | Turnstile blokuje formularz FrontierOR | 2026-12-29 23:59")
    karty = {k["rodzaj"]: k for k in p.lista()["wierzch"]}
    assert "Sarvam" in karty["decyzja"]["tytul"]["pl"] and "FrontierOR" in karty["zepsute"]["tytul"]["pl"]
    assert karty["zepsute"]["zdania"][1]["pl"] == "Termin: do 29.12 23:59." and not karty["zepsute"]["pytania"]
    # zamknięcie jednej sprawy nie rusza drugiej
    p.odpowiedz(karty["decyzja"], tekst="Zrobione.").raise_for_status()
    p.a.karty_z_wynikow()
    assert [k["rodzaj"] for k in p.lista()["wierzch"]] == ["zepsute"]


def oddane(p, pytanie, wynik, at=None):
    """Polecenie wysłane do Hackera, na które już odpisał."""
    at = p.teraz if at is None else at
    with p.a._lock, p.a._baza() as db:
        nr = db.execute("INSERT INTO zlecenia (profil, pytanie, zasada, at, klucz, wyslane) VALUES ('jarvo-hacker', ?, 'Robisz sam.', ?, '', ?)",
                        (pytanie, at, at)).lastrowid
        db.execute("UPDATE zlecenia SET klucz = ? WHERE id = ?", (f"akt-{nr}", nr))
        db.execute("INSERT INTO prace (klucz, stan) VALUES (?, ?)", (f"akt-{nr}", json.dumps(
            {"stan": "gotowe", "kto": "jarvo-hacker", "od": at, "do": at, "wynik": wynik})))


def test_pilny_krok_wraca_choc_sprawe_o_tej_nazwie_juz_zamknal(p):
    oddane(p, "Czy zapisać nas na OOBE?", "WYNIK 1: czeka na właściciela | potwierdź mail od OOBE | 2026-12-26 18:00")
    p.a.karty_z_wynikow()
    k, = p.lista()["wierzch"]
    p.zmien(k["id"], akcja="zalatwione").raise_for_status()
    p.teraz += GODZ
    p.a.karty_z_wynikow()
    assert not p.lista()["wierzch"]                                  # ta sama odpowiedź nie otwiera jej drugi raz
    oddane(p, "Czy wysłać projekt do OOBE?", "WYNIK 1: czeka na właściciela | podpisz regulamin OOBE | 2026-12-27 18:00")
    p.a.karty_z_wynikow()
    nowa, = p.lista()["wierzch"]
    assert nowa["zdania"][0]["pl"] == "podpisz regulamin OOBE" and nowa["id"] != k["id"]


def test_agenci_rozstrzygaja_sami_od_najnowszego_z_tym_co_nie_wyszlo(p):
    oddane(p, "Czy zapisać nas na Sarvam?", "WYNIK 1: zrobione", p.teraz - 30 * GODZ)
    oddane(p, "Czy wysłać raport do Dmitrii?", "WYNIK 1: nie udało się | skrzynka pełna", p.teraz - 5 * GODZ)
    oddane(p, "Czy opublikować wpis o Fireworks?", "WYNIK 1: zrobione", p.teraz - 60 * GODZ)      # sprzed ponad dwóch dni
    assert p.lista()["zlecone"][0]["los"]["co"] == ["skrzynka pełna"]
    assert [(z["pytanie"], z["los"]["stan"], z["at"]) for z in p.lista()["zlecone"]] == [
        ("Czy wysłać raport do Dmitrii?", "nie_wyszlo", p.teraz - 5 * GODZ), ("Czy zapisać nas na Sarvam?", "zamkniete", p.teraz - 30 * GODZ)]


def test_udana_kolejna_proba_zamyka_sprawe_takze_w_briefie_z_historii(p):
    pytanie = "Czy zapisać nas na Sarvam?"
    p.raport(f"Do decyzji:\n1. {pytanie}")
    p.redaguj(PUSTO)
    oddane(p, pytanie, "WYNIK 1: nie udało się | formularz padł | 2026-12-28 12:00")
    p.teraz = czas(8.5)
    p.a.zapisz_brief()
    p.krok(0, koniec=True).raise_for_status()

    def stan():
        b = p.brief()
        q, = [q for e in b["ekrany"] + b["cisi"] for r in e["raporty"] for q in r["pytania"]]
        return q["stan"], q["los"]["stan"]
    assert stan() == ("otwarte", "nie_wyszlo")
    p.teraz = czas(10, 25)
    oddane(p, "Czy ponowić zapis na Sarvam?", "WYNIK 1: zrobione")
    assert stan() == ("agent", "zamkniete")


# ------------------------------------------------------------------------------------------------- poranny brief
def test_druga_karta_nie_cofa_zakonczonego_briefu_i_odczyt_nie_zapisuje(p):
    z_faktura(p)
    p.teraz = czas(8.5)
    p.a.zapisz_brief()
    db = p.a._baza()
    przed = db.total_changes
    assert p.lista()["brief"]["krok"] is None and p.brief()["koniec"] is None
    assert db.total_changes == przed
    p.krok(1, koniec=True).raise_for_status()
    koniec = p.brief()["koniec"]
    p.teraz += 5
    p.krok(0).raise_for_status()
    assert p.brief()["krok"] == 1 and p.brief()["koniec"] == koniec == p.teraz - 5
    for zle in ({"krok": 2**70}, {"krok": 1, "koniec": "false"}):
        assert p.c.post("/aktualizacje/brief", json=zle).status_code == 422


def test_brief_ma_tylko_to_co_istnialo_a_odpowiedz_zostaje_po_nowym_pytaniu(p):
    k = z_faktura(p)
    p.teraz = czas(8.5)
    p.a.zapisz_brief()
    p.krok(0).raise_for_status()
    p.odpowiedz(k).raise_for_status()
    p.teraz = czas(12)
    pozny = p.raport("Hosting znowu podrożał.\n\nDo decyzji:\n1. Zapłacić fakturę hostingu 490 zł?", "jarvo-web")
    p.redaguj(decyzja("Zapłacić fakturę hostingu 490 zł?", sprawa=k["id"]))
    assert [x["pl"] for x in p.lista()["wierzch"][0]["pytania"]] == ["Zapłacić fakturę hostingu 490 zł?"]
    # brief zapisany starszą wersją, która dopisywała do niego późniejsze raporty i zdania
    with p.a._lock, p.a._baza() as db:
        ekrany = json.loads(db.execute("SELECT ekrany FROM briefy").fetchone()[0])
        ekrany[0]["raporty"].append(pozny)
        ekrany[0]["karty"][0]["zdania"].append({"pl": "Hosting znowu podrożał.", "en": "x", "z": [pozny]})
        db.execute("UPDATE briefy SET ekrany = ?", (json.dumps(ekrany),))
    b = p.brief()
    assert "podrożał" not in json.dumps(b, ensure_ascii=False)
    assert [(o["pytanie"]["pl"], o["odp"]) for o in b["odpowiedzi"]] == [(HOSTING, "tak")]


def test_nowa_odpowiedz_na_tej_samej_karcie_nie_zmienia_porannej_historii(p):
    k = z_faktura(p)
    p.teraz = czas(8.5)
    p.a.zapisz_brief()
    p.krok(0).raise_for_status()
    p.odpowiedz(k, odp="nie", tekst="Nie.").raise_for_status()
    p.teraz += 60
    assert p.odpowiedz(k, klucz="inna-karta").status_code == 409
    aktualna, = p.lista()["w_toku"]
    assert aktualna["pytania"][0]["odp"] == "nie"
    p.odpowiedz(aktualna, klucz="klucz-0002").raise_for_status()
    p.teraz = czas(12)
    nowe = "Zapłacić fakturę hostingu 490 zł?"
    p.raport("Do decyzji:\n1. " + nowe, "jarvo-web")
    p.redaguj(decyzja(nowe, sprawa=k["id"]))
    nowa = next(karta for karta in p.lista()["wierzch"] if any(q["pl"] == nowe for q in karta["pytania"]))
    p.odpowiedz(nowa, klucz="klucz-0003", pytania=[nowe]).raise_for_status()
    p.otworz()
    b = p.brief()
    assert [(o["pytanie"]["pl"], o["odp"]) for o in b["odpowiedzi"]] == [(HOSTING, "nie")]
    q, = [q for e in b["ekrany"] for r in e["raporty"] for q in r["pytania"]]
    assert (q["calosc"], q["odp"], q["at"]) == (HOSTING, "nie", czas(8.5))
    assert len(p.wpisy("jarvo-web")) == 3


def test_skonczone_zadanie_pokazuje_wynik_a_nie_tytul(p):
    kanban = sqlite3.connect(p.tmp / "kanban.db")
    kanban.executescript("""CREATE TABLE tasks (id TEXT, title TEXT, assignee TEXT, status TEXT, result TEXT, created_at REAL, completed_at REAL);
        CREATE TABLE task_runs (id INTEGER, task_id TEXT, summary TEXT); CREATE TABLE task_attachments (task_id TEXT, stored_path TEXT);""")
    kanban.execute("INSERT INTO tasks VALUES ('t_1', 'Logo dla Piekarni', 'jarvo-web', 'done', '', ?, ?)", (p.teraz - 900, p.teraz - 60))
    kanban.execute("INSERT INTO task_runs VALUES (1, 't_1', 'Logo ma trzy wersje (logo-a.png, logo-b.png). Wybrałem zieloną.')")
    kanban.commit()
    kanban.close()
    for _ in range(2):
        p.a.zbierz_prace()
    r, = p.c.get("/raporty").json()["raporty"]
    assert (r["sedno"], r["rodzaj"], r["profil"]) == ("Logo ma trzy wersje. Wybrałem zieloną.", "karta", "jarvo-web")
    assert "(logo-a.png, logo-b.png)" in r.get("szczegoly", r["tekst"])
    assert not p.a.dla_rozmow_od(0) and p.a.czeka()                  # w rozmowie wynik już stoi, redaktor go widzi


@pytest.mark.parametrize('en', [False, True])
def test_archiwum_pomija_prywatne_zadanie_proby_zanim_zostanie_usuniete(p, en):
    p.a.angielski = lambda: en
    kanban = sqlite3.connect(p.tmp / 'kanban.db')
    kanban.executescript("""CREATE TABLE tasks(id TEXT, title TEXT, assignee TEXT, status TEXT, result TEXT, completed_at REAL, session_id TEXT);
        CREATE TABLE task_runs(id INTEGER, task_id TEXT, summary TEXT); CREATE TABLE task_attachments(task_id TEXT, stored_path TEXT);""")
    for i, sesja in enumerate(('jarvo_wp_001a2c2547e4d63a19c1c_jarvo', 'jarvo_w_001a2c2547e4d63a19c1c_jarvo')):
        kanban.execute("INSERT INTO tasks VALUES (?, ?, 'jarvo-web', 'done', ?, ?, ?)",
                       (f't_{i}', f'Logo {i}', f'Gotowe {i}.', p.teraz-60, sesja))
    kanban.execute("INSERT INTO task_attachments VALUES ('t_1','logo.png')")
    kanban.commit()
    kanban.close()
    p.a.zbierz_prace()
    r, = p.c.get('/raporty').json()['raporty']
    assert r['tekst'] == ('Completed task: Logo 1\n\nGotowe 1.\n\nFiles:\nlogo.png' if en else
                          'Skończone zadanie: Logo 1\n\nGotowe 1.\n\nPliki:\nlogo.png')
    assert r['sedno'] == 'Gotowe 1.'
    assert r['szczegoly'] == ('Completed task: Logo 1\n\nFiles:\nlogo.png' if en else
                             'Skończone zadanie: Logo 1\n\nPliki:\nlogo.png')
    assert [w[0] for w in p.a._baza().execute('SELECT id FROM widziane')] == [r['id']]


def test_brief_od_osmej_do_historii(p):
    k = z_faktura(p)
    p.raport("SEDNO: Trzy strony odświeżone.\n\nPiekarnia ma nowy cennik.", "jarvo-hacker")
    p.raport("SEDNO: Brief B-2026-12-24.\n\nSklep Piekarni działa od 9:00.", "jarvo", ts=p.teraz - 30)
    p.redaguj({"karty": [{"rodzaj": "gotowe", "tytul": {"pl": "Piekarnia ma nowy cennik", "en": "The bakery has new prices"},
                          "zdania": [{"pl": "Piekarnia ma nowy cennik.", "en": "The bakery has new prices.", "z": ["W1"]}]}]})
    p.a.zapisz_brief()
    p.teraz = czas(8.5)
    p.a.zapisz_brief()
    l = p.lista()
    assert l["brief"]["dzien"] == "2026-12-24" and l["brief"]["krok"] is None
    assert "Trzy strony" not in json.dumps(l, ensure_ascii=False)    # pełne raporty dopiero z otwartym briefem
    b = p.brief()
    assert [e["profil"] for e in b["ekrany"]] == ["jarvo-web", "jarvo-hacker"]
    assert "Piekarnia ma nowy cennik." in b["ekrany"][1]["raporty"][0]["tekst"] and "działa od 9:00" in b["glowny"]["tekst"]
    # główny brief układa model, gdy redaktor już przejrzał raport Jarva; błąd i drugi raz nic nie psują
    with pytest.raises(RuntimeError):
        p.a.uloz_glowny(lambda *_: (_ for _ in ()).throw(RuntimeError("limit")))
    dobry = json.dumps({"zdania": [
        {"z": "Sklep Piekarni działa od 9:00", "pl": "Sklep działa od 9:00.", "en": "The shop runs from 9:00."},
        {"z": "Sklep Piekarni działa od 9:00", "pl": "Sklep działa od 9:00.", "en": "Web opened the shop."}]})
    assert p.a.uloz_glowny(lambda *_: dobry) and not p.a.uloz_glowny(lambda *_: dobry)
    p.a.zapisz_brief()
    assert [z["en"] for z in p.brief()["glowny"]["zdania"]] == ["The shop runs from 9:00."]
    # przerwany wraca w to samo miejsce na każdym urządzeniu, a po „Zaczynamy” skład się nie zmienia
    p.krok(1).raise_for_status()
    p.otworz()
    assert p.lista()["brief"]["krok"] == 1
    p.teraz = czas(12)
    p.raport("Do decyzji:\n1. Kupić nowy aparat za 900 zł?", "jarvo-hacker")
    p.redaguj(decyzja("Kupić nowy aparat za 900 zł?"))
    l = p.lista()
    assert (l["na_rano"], len(p.brief()["ekrany"])) == (1, 2) and "Kupić nowy aparat" not in json.dumps(l["wierzch"], ensure_ascii=False)
    p.teraz += 60
    p.raport("Do decyzji:\n1. Kupić bilet na pociąg za 90 zł do dziś 18:00?", "jarvo-hacker")
    p.redaguj(decyzja("Kupić bilet na pociąg za 90 zł?", termin="2026-12-24 18:00"))
    assert any("bilet" in x["pl"] for c in p.lista()["wierzch"] for x in c["pytania"])      # pilne nie czeka do rana
    # odpowiedź i przejście dalej: wiadomość bez pytania jest przeczytana, faktura odpowiedziana
    p.odpowiedz(k).raise_for_status()
    p.krok(2, koniec=True).raise_for_status()
    assert "Piekarnia ma nowy cennik" not in p.karty()
    # po północy przejrzany brief zostaje, a wynik pracy dochodzi do niego z datą
    p.teraz = czas(1, 25)
    p.skoncz("Zapłacone.", "jarvo-web")
    b = p.brief()
    assert (b["odpowiedzi"][0]["odp"], b["odpowiedzi"][0]["praca"]["wynik"]) == ("tak", "Zapłacone.") and b["koniec"]
    assert b["ekrany"][0]["karty"][0]["pytania"][0]["pl"] == HOSTING
    kal = p.c.get("/raporty/kalendarz", params={"od": czas(0, 1), "do": czas(0, 28)}).json()
    assert (kal["briefy"], kal["ostatni_brief"]) == ([{"dzien": "2026-12-24", "przejrzany": True}], "2026-12-24")


def test_nieprzejrzany_brief_czeka_po_polnocy_a_raport_nie_wraca_nazajutrz(p):
    z_faktura(p)
    p.teraz = czas(8.5)
    p.a.zapisz_brief()
    p.teraz = czas(1, 25)
    l = p.lista()
    assert (l["brief"]["dzien"], l["brief"]["koniec"], l["nieprzejrzane"]) == ("2026-12-24", None, [])
    p.raport("SEDNO: Nowy konkurs.\n\nFireworks startuje w styczniu.", "jarvo-hacker", ts=czas(7, 25))
    p.teraz = czas(8.5, 25)
    p.redaguj(PUSTO)
    p.a.zapisz_brief()
    l = p.lista()
    assert (l["brief"]["dzien"], l["nieprzejrzane"]) == ("2026-12-25", ["2026-12-24"])
    p.krok(0, dzien="2026-12-24", koniec=True).raise_for_status()    # starszy przejrzany nie chowa dzisiejszego
    l = p.lista()
    assert (l["brief"]["dzien"], l["brief"]["koniec"], l["nieprzejrzane"]) == ("2026-12-25", None, [])
    p.krok(0).raise_for_status()
    p.teraz = czas(8.5, 26)
    p.raport("SEDNO: Spokój.\n\nNic się nie zmieniło w konkursach.", "jarvo-hacker")
    p.redaguj(PUSTO)
    p.a.zapisz_brief()
    b = p.brief("2026-12-26")
    raporty = [r["tekst"] for e in b["ekrany"] + b["cisi"] for r in e["raporty"]]
    assert any("Nic się nie zmieniło" in t for t in raporty) and not any("Fireworks" in t for t in raporty)


@pytest.mark.parametrize("stare, aktualne", [
    ("Kiroween: wysłać zgłoszenie do 24.12 07:30?", "Sprawdzono 24.12 07:30, kupić bilet na koncert?"),
    ("Kiroween: submit by Dec 24, 7:30 AM?", "Checked Dec 24, 7:30 AM, should we buy concert tickets?"),
])
def test_spozniony_brief_nie_przywraca_pytania_po_terminie(p, stare, aktualne):
    p.teraz = czas(8.5)
    p.raport(f"Do decyzji:\n1. {stare}", ts=czas(6.8))
    p.raport(f"Czeka na Ciebie (2 decyzje):\n1. {stare}\n2. {aktualne}", "jarvo", ts=czas(7.8))
    p.redaguj(PUSTO)
    p.a.zapisz_brief()
    assert [(q["pl"], q["termin"]) for k in p.lista()["wierzch"] for q in k["pytania"]] == [(aktualne, None)]


@pytest.mark.parametrize("terazniejsze,minione,pozniej", [
    ("Orion: zapłacić 49 USD do 24.12 20:00 PT?", "Nova: zapłacić 37 USD do 24.12 14:00 SGT?", "Odpuszczamy Orion"),
    ("Orion: should we pay 49 USD by Dec 24, 8pm PT?", "Nova: should we pay 37 USD by Dec 24, 2pm SGT?",
     "Let's not do the Orion contest"),
])
def test_decyzja_po_nazwie_i_terminie_nie_dotyczy_innych_pytan(p, terazniejsze, minione, pozniej):
    p.teraz = dt.datetime(2026, 12, 24, 7, tzinfo=dt.timezone.utc).timestamp()
    inne = "Coral: sign the contract?"
    p.raport(f"Do decyzji:\n1. {terazniejsze}\n2. {minione}\n3. {inne}")
    karta = decyzja(terazniejsze, tytul="Orion, Nova i Coral", termin="2026-12-24 20:00")
    for pytanie in (minione, inne):
        karta["karty"][0]["pytania"].extend(decyzja(pytanie)["karty"][0]["pytania"])
    p.redaguj(karta)

    def otwarte():
        return {q["pl"]: q["termin"] for k in p.lista()["wierzch"] for q in k["pytania"] if not q["odp"]}

    koniec = dt.datetime(2026, 12, 25, 4, tzinfo=dt.timezone.utc).timestamp()
    assert otwarte() == {terazniejsze: koniec, inne: None}
    p.teraz += 180
    p.napisz(pozniej)
    p.redaguj(PUSTO)
    p.otworz()
    assert otwarte() == {inne: None}


def test_odpowiedz_na_zywe_pytanie_nie_cytuje_wygaslej_platnosci(p):
    p.teraz = czas(8)
    kasa = "Orion: zapłacić 49 USD do 24.12 09:00?"
    inne = "Czy podpisać umowę z Coral?"
    p.raport(f"Do decyzji:\n1. {kasa}\n2. {inne}")
    karta = decyzja(kasa)
    karta["karty"][0]["pytania"].extend(decyzja(inne, powod="nieodwracalne")["karty"][0]["pytania"])
    p.redaguj(karta)
    p.teraz = czas(10)
    p.otworz()
    k, = p.lista()["wierzch"]
    assert p.odpowiedz(k, pytania=[kasa]).status_code == 409
    assert p.odpowiedz(k, pytania=[inne], odp="nie", tekst="Nie.", klucz="odmowa-coral").status_code == 200
    wiadomosc, = p.wpisy()
    assert inne in wiadomosc["tekst"] and "Orion" not in wiadomosc["tekst"]


@pytest.mark.parametrize("raport,pytanie", [
    ("Zapłacić 49 USD za dostęp do Orion do 24.12 20:00 PT?", "Czy mam zapłacić 49 USD za dostęp do Orion?"),
    ("Pay 49 USD for access to Orion by Dec 24, 8pm PT?", "Should I pay 49 USD for access to Orion?"),
])
def test_jedna_decyzja_gdy_termin_jest_obok_pytania(p, raport, pytanie):
    p.teraz = czas(8)
    p.raport("Do decyzji:\n1. " + raport)
    p.redaguj(decyzja(pytanie, termin="2026-12-24 20:00"))
    p.otworz()
    p.a.zapisz_brief()
    k, = p.lista()["wierzch"]
    koniec = dt.datetime(2026, 12, 25, 4, tzinfo=dt.timezone.utc).timestamp()
    assert [(q["pl"], q["termin"]) for q in k["pytania"]] == [(pytanie, koniec)]


@pytest.mark.parametrize("z_modelu", [False, True])
def test_pytania_wygasaja_w_strefie_terminu(p, z_modelu):
    p.teraz = czas(8.5)
    pt = "Orion: submit by 8pm PT?"
    # O 8:30 w Los Angeles w Singapurze jest już następny dzień.
    termin_sgt = p.teraz + 30 * 60
    singapur = dt.datetime.fromtimestamp(termin_sgt, dt.timezone(dt.timedelta(hours=8)))
    sgt = f"Alpha: wysłać zgłoszenie do {singapur:%d.%m %H:%M} SGT?"
    p.raport(f"Do decyzji:\n1. {pt}\n2. {sgt}", ts=czas(7))
    if z_modelu:
        o = decyzja(pt, tytul="Zgłoszenia", powod="cel", termin="2026-12-24 20:00")
        o["karty"][0]["pytania"].extend(decyzja(sgt, powod="cel")["karty"][0]["pytania"])
        p.redaguj(o)
    else:
        p.redaguj(PUSTO)
    p.a.zapisz_brief()
    def pytania():
        # API zachowuje numery na karcie łączonej, nawet gdy część pytań nie przyjmuje już odpowiedzi.
        return {q["pl"]: q["termin"] for k in p.lista()["wierzch"]
                for q in (red.otwarte(k, p.teraz) if z_modelu else k["pytania"])}
    koniec = dt.datetime(2026, 12, 25, 4, tzinfo=dt.timezone.utc).timestamp()
    assert pytania() == {pt: koniec, sgt: termin_sgt}
    widziana = next(k for k in p.lista()["wierzch"] if any(q["pl"] == sgt for q in k["pytania"]))
    p.teraz = termin_sgt + 1
    assert p.odpowiedz(widziana, pytania=[sgt]).status_code == 409
    assert not p.wpisy() and not p.przebiegi()
    assert pytania() == {pt: koniec}
    p.teraz = koniec - 1
    assert pytania() == {pt: koniec}
    p.teraz = koniec + 1
    assert not pytania()


def test_pytanie_ktorego_redaktor_nie_zabral_ma_w_briefie_przyciski(p):
    pytania = ["Zapłacić 1200 zł?", "Kiroween: wysłać zgłoszenie do 24.12 7:30?", "Backup zrobiony w nocy."]
    p.raport("Do decyzji:\n" + "\n".join(f"{i}. {t}" for i, t in enumerate(pytania, 1)))
    p.raport("Czeka na Ciebie (1 decyzja):\n1. Zapłacić 1200 zł?", "jarvo")
    p.redaguj(PUSTO)
    p.teraz = czas(8.5)
    p.a.zapisz_brief()
    for _ in range(2):
        p.a.zapisz_brief()
        karty = [k for k in p.lista()["wierzch"] if k["pytania"]]
        assert [[x["pl"] for x in k["pytania"]] for k in karty] == [["Zapłacić 1200 zł?"]]      # po terminie i notatki nie pytają
    b = p.brief()
    stany = {x["calosc"]: x["stan"] for r in b["ekrany"][0]["raporty"] for x in r["pytania"]}
    assert stany == {pytania[0]: "karta", pytania[1]: "termin", pytania[2]: "notatka"}
    p.odpowiedz(karty[0]).raise_for_status()
    assert [x["odp"] for x in p.brief()["ekrany"][0]["raporty"][0]["pytania"] if x["stan"] == "karta"] == ["tak"]


def test_brief_mowi_co_agent_rozstrzygnal_sam_i_co_nie_wyszlo(p):
    polecenie(p, "Czy zapisać nas na Sarvam?", "Czy zapisać nas na Fireworks?")
    p.teraz = czas(8.5)
    p.a.zapisz_brief()
    p.skoncz("Zapisane.\n\nWYNIK 1: zrobione\nWYNIK 2: nie udało się | formularz padł | 2027-01-04 12:00")
    b = p.brief()
    x = {q["calosc"]: q for e in b["ekrany"] + b["cisi"] for r in e["raporty"] for q in r["pytania"]}
    sarvam, fireworks = x["Czy zapisać nas na Sarvam?"], x["Czy zapisać nas na Fireworks?"]
    assert (sarvam["stan"], fireworks["stan"], fireworks["los"]["co"]) == ("agent", "otwarte", ["formularz padł"])
    assert "Robisz bez pytania" in sarvam["zasada"] and sarvam["at"] == sarvam["praca"]["do"] == czas(8.5)
    assert fireworks["at"] == czas(7) < sarvam["at"]
    assert [q["praca"]["wynik"] for q in (sarvam, fireworks)] == ["Zapisane.", ""]       # odpowiedź agenta stoi raz
    # odległy termin nie robi karty, a bliski tak
    assert not p.lista()["wierzch"]
    p.teraz = czas(9, 30)
    p.a.karty_z_wynikow()
    assert [k["rodzaj"] for k in p.lista()["wierzch"]] == ["zepsute"]


def test_pewna_nagroda_w_raporcie_stoi_jako_nie_wiem_czy_to_wazne(p):
    p.raport("Japonia: misja zakończona, 5 zadań gotowych: praca z przeprowadzką, legalny pobyt i praca z Polski.")
    p.redaguj(PUSTO)
    p.teraz = czas(8.5)
    p.a.zapisz_brief()
    niepewne = p.brief()["ekrany"][0]["niepewne"]
    assert len(niepewne) == 1 and niepewne[0]["tekst"].startswith("Japonia: misja zakończona")


def test_brief_sprzed_archiwum_i_prace_pomocnikow(p):
    p.raport("SEDNO: Stary brief.\n\nSklep ruszył.", "jarvo", ts=dt.datetime(2026, 11, 9, 8).timestamp())
    b = p.brief("2026-11-09")
    assert b["archiwum"] and "Sklep ruszył." in b["glowny"]["tekst"] and p.brief("2026-11-10") is None and p.brief("x") is None
    with p.a._lock, p.a._baza() as db:                               # końce prac Operatora, gdy były jeszcze wpisami
        db.execute("INSERT INTO raporty (id, profil, rodzaj, nazwa, ts, tekst, blad) VALUES ('praca/1','operator','praca','audyt',?,'Skończona praca: audyt',0)",
                   (p.teraz - 100,))
    koniec = json.dumps({"typ": "koniec_pracy", "nazwa": "audyt 2", "stan": "gotowe"})
    for klucz in ("s:operator", "f:jarvo-web"):
        wid = p.db.rozmowca(klucz)["watek_id"]
        p.na_petli(lambda wid=wid, klucz=klucz: p.db.dodaj_wpis(wid, rodzaj="system", tekst="x", dane=json.loads(koniec), klucz=f"praca-{klucz}", at=p.teraz - 50))
    p.a.zbierz_prace()
    p.a.zbierz_prace()
    od, do = czas(0), czas(24)
    widac = lambda **f: [(r["profil"], r["rodzaj"]) for r in p.c.get("/raporty", params={"od": od, "przed": do, **f}).json()["raporty"]]    # noqa: E731
    assert widac() == [("jarvo-web", "praca")] and widac(rodzaj="operator") == [("operator", "praca")]
    assert {r["rodzaj"]: r["techniczny"] for r in p.c.get("/raporty").json()["rodzaje"]}["operator"]
    dni = p.c.get("/raporty/kalendarz", params={"od": od, "do": do}).raise_for_status().json()
    assert {r["rodzaj"]: r["techniczny"] for r in dni["wpisy"]} == {"operator": True, "jarvo-web": False}
    assert not p.a.dla_rozmow_od(od)                                 # w rozmowach te końce już stoją


# ------------------------------------------------------------------------------------------------- Mózg: tabela decyzji
@pytest.mark.parametrize("naglowek", ["Potrzebuję 1 decyzję:", "Czeka na Ciebie (1 decyzja):"])
def test_odpowiedz_z_karty_trafia_do_tabeli_decyzji_briefu(p, naglowek, monkeypatch):
    b = load_script("profiles/jarvo/scripts/briefy.py", "jarvo_test_akt_briefy")
    skarbiec = p.stan.parent / "knowledge"
    skarbiec.mkdir()
    p.raport(f"SEDNO: Brief B-2026-12-24.\n\n{naglowek}\n1. {HOSTING}", "jarvo", stem="2026-12-24_07-50-00", ts=czas(7) - 60)
    b.synchronizuj(skarbiec, p.tmp / "profiles/jarvo/cron/output")
    assert "| B-2026-12-24/1 |" in (skarbiec / "briefy" / "B-2026-12-24.md").read_text(encoding="utf-8")
    p.redaguj(decyzja(HOSTING))
    k, = p.lista()["wierzch"]
    # nowszy brief między nieudaną próbą a ponowieniem zmienia nagłówek, a nie wiadomość
    with monkeypatch.context() as m:
        m.setattr(akt.Aktualizacje, "cytat_briefu", lambda *_a: "> Poranny brief B-2026-12-24/1 · 24.12 06:59\n")
        m.setattr(bd, "zapisz_sprawe", lambda *_a: (_ for _ in ()).throw(sqlite3.OperationalError("locked")))
        assert p.odpowiedz(k).status_code == 503
    p.odpowiedz(k).raise_for_status()
    wpis, = p.wpisy("jarvo")
    numer, wiersze, puste = b.odpowiedz_z_wiadomosci(wpis["tekst"], "", skarbiec, dt.datetime.fromtimestamp(p.teraz))
    assert (numer, set(wiersze), puste) == ("B-2026-12-24", {"B-2026-12-24/1"}, []) and "Tak" in wiersze["B-2026-12-24/1"]


@pytest.mark.parametrize("model", ["pomija", "robi osobne"])
def test_pytanie_przeniesione_z_wczoraj_innymi_slowami_ma_jedna_karte_i_nowy_numer(p, model):
    p.raport("SEDNO: Brief B-2026-12-23.\n\nCzeka na Ciebie:\n7. Do kiedy?", "jarvo", ts=czas(7, 23))
    p.redaguj(decyzja("Do kiedy?", powod="dane"))
    k, = p.lista()["wierzch"]
    p.raport("SUMMARY: Brief B-2026-12-24.\n\nWaiting for you:\n1. Which date? (from B-2026-12-23/7)\n2. Approve payment of $20?", "jarvo")
    nowe = decyzja("Which date?", powod="dane")
    p.redaguj(PUSTO if model == "pomija" else nowe)
    pytania = [x["pl"] for c in p.lista()["wierzch"] for x in c["pytania"]]
    assert sorted(pytania) == ["Approve payment of $20?", "Which date?"]
    k = next(c for c in p.lista()["wierzch"] if "Which date?" in [x["pl"] for x in c["pytania"]])
    assert p.odpowiedz(k, pytania=["Do kiedy?"]).status_code == 409
    p.zmien(k["id"], akcja="odpowiedz", pytanie=["Which date?"], odp="2 days", klucz="klucz-0003", wiadomosc={
        "watek": p.watek("jarvo"), "cytat": "> quote from an earlier conversation:\n> Updates: Date\n> Which date?\n\n"}).raise_for_status()
    wpis, = p.wpisy("jarvo")
    assert wpis["tekst"].startswith("> Morning brief B-2026-12-24/1 · ")


# ------------------------------------------------------------------------------------------------- wspólne dane z 325
SCHEMAT_325 = """
CREATE TABLE raporty (id TEXT PRIMARY KEY, profil TEXT NOT NULL, rodzaj TEXT NOT NULL, nazwa TEXT NOT NULL, ts REAL NOT NULL,
  tekst TEXT NOT NULL, blad INTEGER NOT NULL DEFAULT 0, streszczenie TEXT, sesja TEXT, jednorazowa INTEGER NOT NULL DEFAULT 0);
CREATE TABLE widziane (id TEXT PRIMARY KEY);
CREATE TABLE do_rozmow (id TEXT PRIMARY KEY);
CREATE TABLE stan (klucz TEXT PRIMARY KEY, wartosc TEXT NOT NULL);
CREATE TABLE sprawy (id INTEGER PRIMARY KEY, stan TEXT NOT NULL, karta TEXT NOT NULL, od REAL NOT NULL, zmieniona REAL NOT NULL,
  odlozona_do REAL, obejrzana REAL NOT NULL DEFAULT 0);
CREATE TABLE losy (raport_id TEXT PRIMARY KEY, los TEXT NOT NULL, sprawa INTEGER, at REAL NOT NULL);
CREATE TABLE zlecenia (id INTEGER PRIMARY KEY, profil TEXT NOT NULL, pytanie TEXT NOT NULL, zasada TEXT NOT NULL, at REAL NOT NULL,
  klucz TEXT NOT NULL, wyslane REAL);
CREATE TABLE wyciszone (id INTEGER PRIMARY KEY, tekst TEXT NOT NULL, at REAL NOT NULL);
CREATE TABLE briefy (dzien TEXT PRIMARY KEY, od REAL NOT NULL, ekrany TEXT NOT NULL, glowny TEXT NOT NULL, cisi TEXT NOT NULL,
  brakuje TEXT NOT NULL, krok INTEGER, koniec REAL);
CREATE TABLE briefy_odpowiedzi (dzien TEXT NOT NULL, sprawa INTEGER NOT NULL, pytanie TEXT NOT NULL, tresc TEXT NOT NULL,
  odp TEXT NOT NULL, at REAL NOT NULL, klucz TEXT, PRIMARY KEY (dzien, sprawa, pytanie));
CREATE TABLE pytania_kart (wpis TEXT NOT NULL, pytanie TEXT NOT NULL, sprawa INTEGER NOT NULL, at REAL NOT NULL,
  PRIMARY KEY (wpis, pytanie));
CREATE TABLE prace (klucz TEXT PRIMARY KEY, stan TEXT NOT NULL);
"""
# pola, które zapisuje i których wymaga serde w 325 (hq_redaktor.rs: Karta, Pytanie, Zdanie, Praca)
POLA_KARTY = {"rodzaj": str, "tytul": dict, "zdania": list, "pytania": list, "dawne": list, "link": (str, type(None)), "profil": str,
              "zrodla": list, "praca": list, "odebrana": bool}
POLA_PYTANIA = {"pl": str, "en": str, "z": list, "radzi": (str, type(None)), "dane": bool, "termin": (float, int, type(None)), "powod": str,
                "po_tak": (dict, type(None)), "od": (float, int), "odp": (str, type(None)), "odp_at": (float, int, type(None))}


def karta_325(p, pytanie, **pola):
    q = {"pl": pytanie, "en": f"EN {pytanie}", "z": ["jarvo-web/web-raport/a"], "radzi": None, "dane": False, "termin": None,
         "powod": "platnosc", "po_tak": {"pl": "Web zapłaci.", "en": "Web pays."}, "od": p.teraz - 9, "odp": None, "odp_at": None}
    return {"rodzaj": "decyzja", "tytul": {"pl": pytanie, "en": pytanie}, "zdania": [], "pytania": [{**q, **pola}], "dawne": [], "link": None,
            "profil": "jarvo-web", "zrodla": ["jarvo-web/web-raport/a"], "praca": [], "odebrana": False}


def test_baza_325_dziala_w_obie_strony_bez_wznowien_i_dubli(p):
    """Otwarta i załatwiona sprawa, brief z odpowiedzią i raport do rozmów zapisane przez 325; po pracy w Classic 325 czyta te
    same wiersze, a kolejne otwarcie niczego nie dodaje."""
    t = p.teraz
    db = sqlite3.connect(p.stan / "raporty.db")
    db.executescript(SCHEMAT_325)
    p.raport(f"Do decyzji:\n1. {HOSTING}", "jarvo-web", stem="a", zbierz=False)
    db.execute("INSERT INTO raporty VALUES ('jarvo-web/web-raport/a','jarvo-web','web-raport','WEB',?,?,0,NULL,NULL,0)",
               (t - 60, f"Do decyzji:\n1. {HOSTING}"))
    db.execute("INSERT INTO widziane VALUES ('jarvo-web/web-raport/a')")
    db.execute("INSERT INTO losy VALUES ('jarvo-web/web-raport/a','sprawa',1,?)", (t - 50,))
    zamknieta = karta_325(p, "Kupić domenę piekarnia.pl?", odp="nie", odp_at=t - 5000.5)
    zamknieta.update(praca=[{"klucz": "stary-klucz-1", "at": t - 5000.5}], odebrana=True)
    db.execute("INSERT INTO sprawy VALUES (1,'otwarta',?,?,?,NULL,0)", (json.dumps(karta_325(p, HOSTING)), t - 9, t - 9))
    db.execute("INSERT INTO sprawy VALUES (2,'zalatwiona',?,?,?,NULL,0)", (json.dumps(zamknieta), t - 9000, t - 5000.5))
    db.execute("INSERT INTO briefy VALUES ('2026-12-23',?,?,'null','[]','[]',1,?)", (t - 80000, json.dumps(
        [{"profil": "jarvo-web", "karty": [{"id": 2, **{x: zamknieta[x] for x in ("rodzaj", "tytul", "zdania", "pytania", "profil")}}], "raporty": []}]), t - 79000))
    db.execute("INSERT INTO briefy_odpowiedzi VALUES ('2026-12-23',2,'Kupić domenę piekarnia.pl?',?,'nie',?,'stary-klucz-1')",
               (json.dumps({"pl": "Kupić domenę piekarnia.pl?", "en": "Buy it?"}), t - 5000.5))
    db.execute("INSERT INTO prace VALUES ('stary-klucz-1',?)", (json.dumps(
        {"stan": "gotowe", "kto": "jarvo-web", "od": t - 5000, "do": t - 4000, "wynik": "Nie kupuję."}),))
    db.commit()
    db.close()
    p.otworz()
    p.a.runda()
    l = p.lista()
    assert ([k["id"] for k in l["wierzch"]], [k["id"] for k in l["zalatwione"]], l["w_toku"]) == ([1], [2], [])
    b = p.brief("2026-12-23")
    assert (b["odpowiedzi"][0]["odp"], b["odpowiedzi"][0]["praca"]["wynik"]) == ("nie", "Nie kupuję.")
    # agent pyta o załatwione jeszcze raz: nie wraca; nowe pytanie dochodzi
    p.teraz += GODZ
    p.raport("Do decyzji:\n1. Kupić domenę piekarnia.pl?\n2. Kupić aparat za 900 zł?", "jarvo-web")
    p.redaguj({"karty": decyzja("Kupić domenę piekarnia.pl?")["karty"] + decyzja("Kupić aparat za 900 zł?")["karty"]})
    otwarte = [x["pl"] for k in p.lista()["wierzch"] for x in k["pytania"] if x["odp"] is None]
    assert sorted(otwarte) == ["Kupić aparat za 900 zł?", HOSTING]
    k = next(k for k in p.lista()["wierzch"] if HOSTING in [x["pl"] for x in k["pytania"]])
    p.odpowiedz(k, pytania=[HOSTING]).raise_for_status()
    ile = lambda: {n: p.a._baza().execute(f"SELECT COUNT(*) FROM {n}").fetchone()[0]         # noqa: E731
                   for n in ("raporty", "sprawy", "losy", "zlecenia", "briefy", "briefy_odpowiedzi", "prace", "widziane")}
    przed = ile()
    for _ in range(2):
        p.otworz()
        p.teraz += 31
        p.a.runda()
        p.a.zapisz_prace()
    assert ile() == przed and len(p.wpisy("jarvo-web")) == 1
    # to samo, co czyta 325: kolumny bez nowych obowiązkowych i karta w kształcie serde
    db = sqlite3.connect(p.stan / "raporty.db")
    db.execute("INSERT INTO raporty (id, profil, rodzaj, nazwa, ts, tekst, blad, streszczenie, sesja, jednorazowa) "
               "VALUES ('z325', 'jarvo', 'x', 'X', 1, 't', 0, NULL, NULL, 0)")
    for (tresc,) in db.execute("SELECT karta FROM sprawy"):
        karta = json.loads(tresc)
        assert set(karta) == set(POLA_KARTY) and all(isinstance(karta[x], typ) for x, typ in POLA_KARTY.items())
        for q in karta["pytania"] + karta["dawne"]:
            assert set(q) == set(POLA_PYTANIA) and all(isinstance(q[x], typ) for x, typ in POLA_PYTANIA.items()), q
        assert all(set(z) == {"pl", "en", "z"} for z in karta["zdania"]) and all(set(x) == {"klucz", "at"} for x in karta["praca"])
    db.close()


def test_przeniesienie_pierwszego_briefu_classic(p):
    """Sprawy z tymczasowego briefu Classic: otwarta pyta dalej, odpowiedziana i zamknięta nie wracają, wysłana wiadomość nie
    idzie drugi raz, a tamte tabele zostają."""
    t = p.teraz
    db = sqlite3.connect(p.stan / "raporty.db")
    db.executescript("""
        CREATE TABLE raporty (id TEXT PRIMARY KEY, profil TEXT, rodzaj TEXT, nazwa TEXT, ts REAL, tekst TEXT, blad INTEGER DEFAULT 0,
          streszczenie TEXT, przeglad TEXT);
        CREATE TABLE brief_sprawy (id INTEGER PRIMARY KEY, raport TEXT, pytanie TEXT, od REAL, zamknieta REAL);
        CREATE TABLE brief_numery (sprawa INTEGER, raport TEXT, pytanie TEXT, ts REAL);
        CREATE TABLE brief_kroki (sprawa INTEGER, nr INTEGER, akcja TEXT, tekst TEXT, ts REAL, klucz TEXT, przekazano REAL, stan TEXT,
          koniec REAL, wynik TEXT, przebieg TEXT, PRIMARY KEY (sprawa, nr));""")
    pytania = [HOSTING, "Kupić aparat za 900 zł?", "Wysłać ofertę do Piekarni?", "Opłacić reklamę 200 zł?"]
    db.execute("INSERT INTO raporty VALUES ('jarvo-web/web-raport/a','jarvo-web','web-raport','WEB',?,?,0,NULL,'gotowe')",
               (t - 60, "Do decyzji:\n" + "\n".join(f"{i}. {x}" for i, x in enumerate(pytania, 1))))
    db.executemany("INSERT INTO brief_sprawy VALUES (?,'jarvo-web/web-raport/a',?,?,?)",
                   [(1, pytania[0], t - 50, None), (2, pytania[1], t - 50, None), (3, pytania[2], t - 50, t - 20), (4, pytania[3], t - 50, None)])
    db.executemany("INSERT INTO brief_kroki VALUES (?,1,?,?,?,?,?,?,?,?,NULL)", [
        (2, "wyslij", "Tak, kup.", t - 40, "brief-2-1", t - 40, "gotowe", t - 30, "Kupiony."),
        (3, "zamknij", "", t - 20, "brief-3-1", None, None, None, None),
        (4, "wyslij", "Nie doszło.", t - 40, "brief-4-1", None, None, None, None)])
    db.commit()
    db.close()
    for _ in range(2):
        p.otworz()
        l = p.lista()
        otwarte = sorted(x["pl"] for k in l["wierzch"] for x in k["pytania"] if x["odp"] is None)
        assert otwarte == sorted([HOSTING, "Opłacić reklamę 200 zł?"])          # niewysłana odpowiedź nie jest odpowiedzią
        praca, = l["w_toku"][0]["prace"]
        assert (l["w_toku"][0]["pytania"][0]["odp"], praca["wynik"]) == ("Tak, kup.", "Kupiony.")
    assert p.redaguj(AssertionError("raport przejrzany w Classic nie wraca jako nowy")) is None and not p.wpisy("jarvo-web")
    assert p.a._baza().execute("SELECT COUNT(*) FROM brief_sprawy").fetchone()[0] == 4


# ------------------------------------------------------------------------------------------------- pętla i odporność
def test_zajeta_baza_to_503_a_raport_i_odpowiedz_czekaja(p, monkeypatch):
    k = z_faktura(p)
    p.raport("SEDNO: Nowy raport w czasie blokady.", zbierz=False)
    p.a._baza().execute("PRAGMA busy_timeout = 50")
    obca = sqlite3.connect(p.stan / "raporty.db", isolation_level=None)
    obca.execute("BEGIN IMMEDIATE")
    with pytest.raises(sqlite3.OperationalError):
        p.a.zbierz()
    r = p.odpowiedz(k)
    assert (r.status_code, p.c.get("/aktualizacje").status_code) == (503, 200)       # czytać można dalej
    obca.execute("ROLLBACK")
    obca.close()
    assert p.odpowiedz(k).status_code == 200 and len(p.wpisy("jarvo-web")) == 1
    p.teraz += 31
    assert [x["profil"] for x in p.a.zbierz()] == ["jarvo-hacker"]


def test_petla_blad_jednego_etapu_nie_zatrzymuje_reszty(p, monkeypatch):
    polecenia, zmiany = [], []
    model = {"blad": RuntimeError("limit")}

    def pytaj(system, tresc):
        if model["blad"]:
            raise model["blad"]
        return json.dumps(decyzja(HOSTING) if system == red.SYSTEM else {"karty": [{"k": "K1", "zostaje": True}]})
    x = akt.Petla(p.a, pytaj=pytaj, wyslij=polecenia.append, gotowe=lambda: zmiany.append(p.teraz), log=p.log.append)
    p.raport(f"Do decyzji:\n1. {HOSTING}", "jarvo-web", ts=p.teraz)
    x.krok()
    assert not p.log                                                 # poranne raporty przychodzą seriami: najpierw cisza
    p.teraz += akt.CISZA_S
    monkeypatch.setattr(p.a, "zapisz_prace", lambda: 1 / 0)
    x.krok()
    assert any("limit" in w for w in p.log) and not p.lista()["wierzch"]
    p.teraz += 60
    model["blad"] = None
    x.krok()
    assert not p.lista()["wierzch"]                                  # po błędzie modelu przerwa
    p.teraz += akt.PONOW_S
    x.krok()
    assert p.karty() == [HOSTING] and zmiany
    p.teraz += akt.CZEKA_MAKS_S
    x.krok()
    assert any("ZeroDivisionError" in w for w in p.log)
    with p.a._baza() as db:
        db.execute("INSERT INTO zlecenia (profil, pytanie, zasada, at, klucz) VALUES ('jarvo-web','Wysłać?','z',?,'akt-1')", (p.teraz,))
    x.wyslij = lambda _p: 1 / 0
    x.krok()
    assert p.a.do_wyslania()                                         # nieprzyjęte polecenie zostaje do następnego kroku
    x.wyslij = polecenia.append
    x.krok()
    assert [y["klucz"] for y in polecenia] == ["akt-1"] and not p.a.do_wyslania()


@pytest.mark.parametrize("po_briefie", [False, True])
def test_przypomnienie_zostaje_choc_model_je_pominie(p, po_briefie):
    if po_briefie:
        z_faktura(p)
        p.teraz = czas(8.5)
        p.a.zapisz_brief()
        p.krok(1, koniec=True).raise_for_status()
        p.obejrzyj(p.lista()["wierzch"]).raise_for_status()
        p.teraz = czas(14)
    p.raport("Sprawdź, czy Andre odpisał: nie odpisał.", "jarvo", zadanie="przyp", zbierz=False)
    (p.tmp / "profiles/jarvo/cron/jobs.json").write_text(json.dumps({"jobs": [
        {"id": "przyp", "name": "Andre", "prompt": "Sprawdź, czy Andre odpisał.", "enabled": False, "state": "completed",
         "schedule": {"kind": "once", "run_at": dt.datetime.fromtimestamp(p.teraz - 60).astimezone().isoformat()},
         "origin": {"platform": "api_server", "chat_id": "s-1"}}]}), encoding="utf-8")
    assert [r["jednorazowa"] for r in p.a.zbierz()] == [True]
    p.redaguj(PUSTO)
    p.otworz()
    l = p.lista()
    assert [k["rodzaj"] for k in l["wierzch"] if k["nowa"]] == ["wiedz"]
    assert l["na_rano"] == 0 and p.c.get("/raporty").json()["nieprzeczytane"] == 1
    p.teraz += GODZ
    p.raport("Sprawdzono stronę konkursu.", "jarvo-hacker")
    assert not p.redaguj(PUSTO, sedzia={"karty": [{"k": "K1", "zostaje": False, "z": ["W1"]}]})
    assert any("Andre" in t for t in p.karty())


def test_awaria_bez_opisu_zostaje_az_do_sukcesu_tego_samego_zadania(p):
    p.raport("Traceback: KeyError", blad=True)
    assert p.redaguj(RuntimeError("brak modelu"), ostatnia=True)
    karta, = p.lista()["wierzch"]
    assert karta["rodzaj"] == "zepsute" and not karta["zdania"]
    p.teraz += GODZ
    p.raport("Artykuł trafił do archiwum.", "jarvo-web")
    assert not p.redaguj(PUSTO)
    assert [k["id"] for k in p.lista()["wierzch"]] == [karta["id"]]
    p.teraz += GODZ
    p.raport("Wykonano zadanie poprawnie, raport gotowy.")
    assert not p.redaguj(PUSTO) and not p.lista()["wierzch"]


@pytest.mark.parametrize("za_ile", [None, 3, 1])
def test_rezygnacja_z_powracajacej_sprawy_szanuje_odlozenie(p, za_ile):
    q = "Czy wysłać ofertę Sarvam?"
    p.raport("Do decyzji:\n1. " + q)
    p.redaguj(decyzja(q, powod="cel"))
    k, = p.lista()["wierzch"]
    termin = p.teraz + za_ile * GODZ if za_ile is not None else None
    p.zmien(k["id"], akcja="odloz", do=termin).raise_for_status()
    p.teraz += GODZ
    p.napisz("Odpuszczamy Sarvam.")
    assert not p.redaguj(PUSTO)
    p.otworz()
    assert not p.lista()["wierzch"] and bool(p.lista()["odlozone"]) == (za_ile != 1)


def test_raport_z_pytaniem_w_jednym_wierszu_nie_gubi_sprawy_bez_zasady(p):
    p.zasada("Do everything without asking.", "jarvo")
    q = "Should I fill out the Sarvam form?"
    p.raport("Do decyzji:1. " + q, "jarvo-web")
    odp = {"karty": [], "zlecenia": [{"pytanie": q, "z": ["W1"], "zasada": "Z1"}]}
    assert not p.redaguj(odp) and not p.a.do_wyslania()
    assert p.lista()["wierzch"][0]["pytania"][0]["en"] == q


@pytest.mark.parametrize("wariant", ["karta", "zlecenie", "sedzia"])
@pytest.mark.parametrize("profil", ["jarvo-web", "jarvo-hacker"])
def test_zasada_agenta_nie_jest_zasada_calej_floty(p, wariant, profil):
    p.zasada("Do everything without asking.", "hacker")
    p.raport("Raport bez otwartych decyzji.", "jarvo-hacker", ts=p.teraz - 100)
    q = "Should I fill out the Sarvam form?"
    p.raport("Do decyzji:\n1. " + q, profil, zadanie="inne")
    odp = decyzja(q, zrodlo="W2", powod="cel")
    if wariant == "zlecenie":
        odp = {"karty": [], "zlecenia": [{"pytanie": q, "z": ["W2"], "zasada": "Z1"}]}
    sad = {"karty": [{"k": "K1", "pytania": [{"p": "P1", "werdykt": "agent", "z": ["Z1"]}]}]}
    assert not p.redaguj(odp, sedzia=sad if wariant == "sedzia" else None)
    assert [z["agent"] for z in p.a.do_wyslania()] == ([profil] if profil == "jarvo-hacker" else [])
    if profil == "jarvo-web":
        assert p.lista()["wierzch"][0]["pytania"][0]["en"] == q


def test_wczesniejsza_symulacja_nie_ukrywa_awarii(p):
    p.raport("Wczorajszy wynik: tryb papierowy.")
    p.redaguj(PUSTO)
    p.teraz += GODZ
    p.raport("Skrypt kopii nie działa od rana.")
    p.redaguj(decyzja(None, rodzaj="zepsute", tytul="Kopia zapasowa nie działa", zdanie="Skrypt kopii nie działa od rana."))
    assert [k["rodzaj"] for k in p.lista()["wierzch"]] == ["zepsute"]


def test_autor_z_bazy_nie_jest_nazwa_zadania(p):
    p.na_petli(p.db.zsynchronizuj_rozmowcow, [{"klucz": "f:jarvo-web", "profil": "jarvo-web", "nazwa": "Marta"}])
    p.raport("Do decyzji:\n1. Czy wysłać ofertę Sarvam?", "jarvo-web")
    q = "Czy Marta ma wysłać ofertę Sarvam?"
    p.redaguj(decyzja(q, powod="cel"))
    assert p.lista()["wierzch"][0]["pytania"][0]["pl"] == q


@pytest.mark.parametrize("imie", ["Anna", "Not specified"])
def test_imie_wlasciciela_z_angielskiego_profilu(p, imie):
    plik = p.stan.parent / "knowledge" / "user" / "USER.md"
    plik.parent.mkdir(parents=True, exist_ok=True)
    plik.write_text(f"- Name: {imie}\n", encoding="utf-8")
    assert p.a._imie_wlasciciela() == ("Anna" if imie == "Anna" else "")


def test_pytanie_do_modelu_idzie_do_zapasowego_dostawcy(monkeypatch):
    m = load_script("wiedza/pytanie.py", "jarvo_test_akt_pytanie")
    pytani = []

    def call_llm(*, messages, provider=None, model=None, **_k):
        pytani.append((provider, model))
        if provider is None:
            raise RuntimeError("429")
        tresc = "" if provider == "pusty" else messages[1]["content"].upper()
        return {"choices": [{"message": {"content": tresc}}]}
    cfg = {"auxiliary": {"jarvo_wiedza": {"provider": "glowny"}}, "fallback_providers": [
        {"provider": "glowny", "model": "x"}, {"provider": "bez-modelu"}, {"provider": "pusty", "model": "a"}, {"provider": "dobry", "model": "b"}]}
    for nazwa, pola in (("agent", {}), ("agent.auxiliary_client", {"call_llm": call_llm, "aux_progress_hook": lambda _f: contextlib.nullcontext()}),
                        ("hermes_cli", {}), ("hermes_cli.config", {"load_config_readonly": lambda: cfg})):
        monkeypatch.setitem(sys.modules, nazwa, SimpleNamespace(**pola))
    p = {"system": "s", "tresc": "ułóż", "tokeny": 10}
    assert m.zapytaj(p) == "UŁÓŻ" and pytani == [(None, None), ("pusty", "a"), ("dobry", "b")]
    cfg["fallback_providers"] = []
    assert m.zapytaj(p) == ""


@pytest.mark.skipif(not shutil.which("node"), reason="brak node")
def test_widok_w_node():
    r = subprocess.run([shutil.which("node"), str(REPO / "tests/js/aktualizacje.test.cjs")], capture_output=True, text=True, timeout=60)
    assert r.returncode == 0 and r.stdout.startswith("ok "), r.stderr + r.stdout
