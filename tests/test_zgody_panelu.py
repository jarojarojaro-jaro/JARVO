"""Zgody w panelu: przyciski pod prośbą agenta z Hermesem 1.0.8 i zgoda na płatność, która trafia do rejestru dopiero
razem z wiadomością do agenta. Bez prawdziwych płatności: sklepy są zmyślone, a Komputera tu nie ma."""
from __future__ import annotations

import asyncio
import shutil
import sqlite3
import subprocess
import threading
import time
from pathlib import Path

import pytest

pytest.importorskip("fastapi")
httpx = pytest.importorskip("httpx")

import atrapa_bramy  # noqa: E402
import test_silnik_rozmow as T  # noqa: E402

M, P = T.M, T.P
POKOLENIE = 7
SKLEP = "sklep.test"
ZAPLATA = ("jarvo-zgody (tryb auto): zapłata: 120 zł, odbiorca: Młyn Kaszuby (narzędzie kasa, zaplac). "
           "Zgoda = Twoje „tak” dla tej jednej płatności.")


class Brama108(atrapa_bramy.AtrapaBramy):
    """Prośby o zgodę w kształcie Hermesa 1.0.8 (gateway/session_pending_controls.py, api_server_authority_runs.py):
    `prompt_id` bez `pattern_key`, stan z `pending_controls`, odpowiedź z dokładnie trzema polami."""
    opis = "recursive delete"
    polecenie = "rm -rf /tmp/jarvo-e2e-zgoda"
    gubi_odpowiedz = False

    def _prosba(self, z: dict) -> dict:
        return {"kind": "approval", "prompt_id": z["request_id"], "execution_generation": POKOLENIE,
                "command": self.polecenie, "description": self.opis, "choices": ["once", "deny", "session", "always"]}

    async def _strumien(self, p):
        async for kawalek in super()._strumien(p):
            ev = atrapa_bramy.json.loads(kawalek.decode().removeprefix("data: "))
            if ev["event"] == "approval.request":
                ev = {"event": ev["event"], "timestamp": ev["timestamp"], **self._prosba(ev)}
            elif ev["event"] == "approval.responded":
                ev = {"event": "approval.settled", "timestamp": ev["timestamp"], "prompt_id": p.zgoda["request_id"],
                      "execution_generation": POKOLENIE}
            yield f"data: {atrapa_bramy.json.dumps(ev)}\n\n".encode()

    async def _zadanie(self, metoda, sciezka, agent, dane, *reszta):
        if sciezka.endswith("/approval") and (set(dane) != {"choice", "request_id", "execution_generation"}
                                              or dane["execution_generation"] != POKOLENIE):
            return atrapa_bramy._blad(409, "stale_generation")
        status, odp, naglowki = await super()._zadanie(metoda, sciezka, agent, dane, *reszta)
        if sciezka.endswith("/approval") and status == 200 and self.gubi_odpowiedz:
            self.gubi_odpowiedz = False
            raise httpx.ReadTimeout("brama przyjęła, odpowiedź nie wróciła")
        if "approval" in odp:
            odp["pending_controls"] = [self._prosba(odp.pop("approval"))]
        if metoda == "GET" and "status" in odp:
            odp["execution_generation"] = POKOLENIE
        return status, odp, naglowki


class BramaNaraz(Brama108):
    """`[naraz]`: dwa wywołania z jednej wiadomości modelu pytają jednocześnie. Każde czeka na swój numer, wykonuje się
    zaraz po swojej zgodzie i daje zdarzenie pracy, gdy drugie dalej czeka."""
    naraz = [("120 zł, Młyn Kaszuby", ZAPLATA),
             ("80 zł, Piekarnia Hel", ZAPLATA.replace("120 zł", "80 zł").replace("Młyn Kaszuby", "Piekarnia Hel"))]

    def __init__(self, *a, **kw):
        super().__init__(*a, **kw)
        self.wykonane: list[str] = []

    async def _tura(self, p):
        if "[naraz]" in self._tekst(p.wejscie)[0]:
            p.naraz = {f"req_{i}_{p.id}": (opis, self.loop.create_future()) for i, (_, opis) in enumerate(self.naraz)}
            p.status = "waiting_for_approval"
            for rid in p.naraz:
                p.kolejka.put_nowait({"event": "approval.request", "timestamp": time.time(), "naraz": self._naraz(p, rid)})
            prace = asyncio.gather(*(self._wywolanie(p, rid, co) for rid, (co, _) in zip(p.naraz, self.naraz)))
            stop = asyncio.ensure_future(p.stop.wait())
            await asyncio.wait({prace, stop}, return_when=asyncio.FIRST_COMPLETED)
            stop.cancel()
            if p.stop.is_set():
                prace.cancel()
                await asyncio.gather(prace, return_exceptions=True)
                self._koniec(p, "cancelled", interrupted=True)
                return
        await super()._tura(p)

    async def _wywolanie(self, p, rid, co):
        wybor = await p.naraz[rid][1]
        p.kolejka.put_nowait({"event": "approval.settled", "timestamp": time.time(), "prompt_id": rid,
                              "execution_generation": POKOLENIE})
        if wybor == "once":
            self.wykonane.append(co)
        p.kolejka.put_nowait({"event": "tool.completed", "tool": "zaplac", "duration": 0.01, "error": False,
                              "preview": "ok", "timestamp": time.time()})

    @staticmethod
    def _naraz(p, rid) -> dict:
        return {"kind": "approval", "prompt_id": rid, "execution_generation": POKOLENIE, "description": p.naraz[rid][0],
                "command": "<mcp__kasa__zaplac> (plugin approval rule)", "choices": ["once", "deny", "session", "always"]}

    def _prosba(self, z):
        return z.get("naraz") or super()._prosba(z)

    async def _zadanie(self, metoda, sciezka, agent, dane, *reszta):
        p = self.przebiegi.get(sciezka.split("/")[3]) if sciezka.startswith("/v1/runs/") else None
        naraz = getattr(p, "naraz", None)
        if naraz and sciezka.endswith("/approval"):
            if dane["request_id"] not in naraz or naraz[dane["request_id"]][1].done():
                return atrapa_bramy._blad(409, "approval_not_pending")
            naraz[dane["request_id"]][1].set_result(dane["choice"])
            return 200, {"ok": True}, {}
        status, odp, naglowki = await super()._zadanie(metoda, sciezka, agent, dane, *reszta)
        czekaja = [self._naraz(p, rid) for rid, (_, f) in (naraz or {}).items() if not f.done()]
        if metoda == "GET" and czekaja:
            odp |= {"status": "waiting_for_approval", "pending_controls": czekaja}
        elif metoda == "GET" and naraz and odp["status"] == "waiting_for_approval":
            odp["status"] = "running"
        return status, odp, naglowki


@pytest.fixture
def swiat(tmp_path, monkeypatch):
    monkeypatch.setattr(atrapa_bramy, "AtrapaBramy", BramaNaraz)
    s = T.Swiat(tmp_path)
    config = s.home / "profiles" / "test-e2e-a" / "config.yaml"
    config.write_text("model: x\napprovals:\n  timeout: 60\n", encoding="utf-8")
    yield s
    s.zamknij()


# ------------------------------------------------------------------------------------- przyciski pod prośbą agenta

def prosba(swiat) -> tuple[str, dict]:
    pid = swiat.nowy("@teste2ea [zgoda] zrób to")["przebiegi"][0]["id"]
    return pid, swiat.do_stanu(pid, "czeka_na_zgode")["zgoda"]


def odpowiedz(swiat, pid, z, wybor):
    return swiat.k.post(f"{P}/przebiegi/{pid}/zgoda", json={"wybor": wybor, "request_id": z["request_id"]})


@pytest.mark.parametrize("wybor", ["once", "deny"])
@pytest.mark.parametrize("restart", [False, True])
def test_przyciski_zgody_z_hermesem_1_0_8(swiat, wybor, restart):
    pid, z = prosba(swiat)
    assert z["polecenie"] == "rm -rf /tmp/jarvo-e2e-zgoda" and z["wybory"] == ["once", "deny", "session", "always"]
    if restart:                         # po restarcie panelu prośbę zna już tylko `pending_controls` ze stanu bramy
        swiat.sil.db.zmien_przebieg(pid, zgoda=None, stan="pracuje")
        swiat.restart()
        assert swiat.do_stanu(pid, "czeka_na_zgode")["zgoda"]["request_id"] == z["request_id"]
    r = odpowiedz(swiat, pid, z, wybor)
    assert r.status_code == 200, r.text
    swiat.do_stanu(pid, "gotowe")
    assert swiat.brama.przebiegi[swiat.p(pid)["run_id"]].odpowiedz.startswith(f"zgoda:{wybor} ")
    assert not (swiat.p(pid).get("zgoda") or {}).get("wygasla")


@pytest.mark.parametrize("opis,polecenie,pokaz,ryzyko", [
    (ZAPLATA, "<mcp__kasa__zaplac> (plugin approval rule)", "", "Agent chce zapłacić albo coś kupić"),
    ("jarvo-zgody (tryb auto): usunięcie konta (skrypt przeglądarki): `klik(\"Usuń\")`. Zgoda = Twoje „tak” dla tego "
     "jednego wywołania.", "<browser_exec> (plugin approval rule)", 'klik("Usuń")', "Agent chce usunąć konto"),
    ("jarvo-zgody (tryb auto): płatność albo zakup (skrypt): `python3 kup.py`. Zgoda = Twoje „tak” dla tego jednego "
     "wywołania.", "<terminal> (plugin approval rule)", "python3 kup.py", "Agent chce zapłacić albo coś kupić")])
def test_kazda_platnosc_i_usuniecie_konta_pyta_osobno(swiat, opis, polecenie, pokaz, ryzyko):
    swiat.brama.opis, swiat.brama.polecenie = opis, polecenie
    pid, z = prosba(swiat)
    assert z["wybory"] == ["once", "deny"] and z["ryzyko"] == ryzyko
    assert z["opis"] == opis and z["polecenie"] == pokaz
    for wybor in ("session", "always"):
        assert odpowiedz(swiat, pid, z, wybor).json()["blad"]["kod"] == "zly_wybor"
    assert not [d for d in swiat.brama.dziennik if d["sciezka"].endswith("/approval")]
    assert odpowiedz(swiat, pid, z, "deny").status_code == 200
    swiat.do_stanu(pid, "gotowe")


def test_zwykla_prosba_o_platnosci_w_poleceniu_zachowuje_wybory(swiat):
    swiat.brama.opis = "recursive delete: zapłata: 120 zł, odbiorca: X"
    _, z = prosba(swiat)
    assert z["wybory"] == ["once", "deny", "session", "always"] and z["polecenie"] == swiat.brama.polecenie


def test_ponowienie_po_zgubionej_odpowiedzi_nie_udaje_ze_czas_minal(swiat):
    """Brama przyjęła decyzję, ale odpowiedź do panelu nie wróciła. Drugi klik nie zatwierdza niczego drugi raz."""
    swiat.brama.gubi_odpowiedz = True
    pid, z = prosba(swiat)
    assert odpowiedz(swiat, pid, z, "once").status_code == 503
    for wybor in ("once", "deny"):
        r = odpowiedz(swiat, pid, z, wybor)
        assert r.status_code == 409 and r.json()["blad"]["kod"] == "brak_potwierdzenia"
    swiat.do_stanu(pid, "gotowe")
    assert swiat.brama.przebiegi[swiat.p(pid)["run_id"]].odpowiedz.count("zgoda:once") == 1


@pytest.mark.parametrize("odpowiedz_bramy", ["timeout", "already_resolved"])
def test_nieznany_wynik_nie_zamienia_sie_w_wygasniecie(swiat, monkeypatch, odpowiedz_bramy):
    pid, z = prosba(swiat)
    zadanie = swiat.brama._zadanie
    wyslane = []

    async def bez_pokwitowania(metoda, sciezka, agent, dane, *reszta):
        if sciezka.endswith("/approval"):
            wyslane.append(dane["choice"])
            if odpowiedz_bramy == "timeout":
                raise httpx.ReadTimeout("Odpowiedź nie dotarła")
            return 200, {"status": "already_resolved"}, {}
        return await zadanie(metoda, sciezka, agent, dane, *reszta)

    monkeypatch.setattr(swiat.brama, "_zadanie", bez_pokwitowania)
    pierwsza = odpowiedz(swiat, pid, z, "once")
    assert pierwsza.status_code == (503 if odpowiedz_bramy == "timeout" else 409)
    if odpowiedz_bramy == "timeout":
        swiat.sil.db.zmien_przebieg(pid, zgoda={**z, "wygasa_at": time.time() - 1})
    for wybor in ("deny", "once"):
        r = odpowiedz(swiat, pid, z, wybor)
        assert r.status_code == 409 and r.json()["blad"]["kod"] == "brak_potwierdzenia"
    assert wyslane == ["once"]
    assert pierwsza.json()["blad"]["kod"] == "brak_potwierdzenia"
    assert "Sprawdź wynik" in pierwsza.json()["blad"]["komunikat"]
    assert "Check the result" in pierwsza.json()["blad"]["komunikat_en"]
    assert not swiat.p(pid).get("zgoda")
    assert not any(d["zgoda"].get("wygasla") for _, d in swiat.ramki("przebieg.zgoda") if d["id"] == pid)


def test_timeout_i_odmowa_z_innego_urzadzenia_nie_potwierdzaja_zgody(swiat, monkeypatch):
    pid, z = prosba(swiat)
    poprzednie = swiat.brama._zadanie

    async def odmowa(metoda, sciezka, agent, dane, *reszta):
        if sciezka.endswith("/approval"):
            await poprzednie(metoda, sciezka, agent, {**dane, "choice": "deny"}, *reszta)
            raise httpx.ReadTimeout("utracona odpowiedź")
        return await poprzednie(metoda, sciezka, agent, dane, *reszta)

    monkeypatch.setattr(swiat.brama, "_zadanie", odmowa)
    assert odpowiedz(swiat, pid, z, "once").status_code == 503
    swiat.do_stanu(pid, "gotowe")
    assert swiat.brama.przebiegi[swiat.p(pid)["run_id"]].odpowiedz.startswith("zgoda:deny")
    r = odpowiedz(swiat, pid, z, "once")
    assert r.status_code == 409 and r.json()["blad"]["kod"] == "brak_potwierdzenia"
    assert "potwierdzić" in r.json()["blad"]["komunikat"] and "confirmed" in r.json()["blad"]["komunikat_en"]


# ------------------------------------------------------------------------------------- dwie prośby naraz

(A, OPIS_A), (B, OPIS_B) = BramaNaraz.naraz


def czekaja(swiat, pid, ile):
    """{co: prośba} po opisie, gdy tura czeka na dokładnie `ile` odpowiedzi."""
    def jest():
        p = swiat.p(pid)
        z = p.get("zgoda") or {}
        lista = [{**z, "nastepne": None}, *({**x, "nastepne": None} for x in z.get("nastepne") or [])] \
            if p["stan"] == "czeka_na_zgode" else []
        return {{OPIS_A: A, OPIS_B: B}[x["opis"]]: x for x in lista} if len(lista) == ile else None
    return T.czekaj(jest, 8, f"czekające prośby: {ile}")


def naraz(swiat):
    pid = swiat.nowy("@teste2ea [naraz] zapłać")["przebiegi"][0]["id"]
    z = czekaja(swiat, pid, 2)
    assert list(z) == [A, B] and all(x["request_id"] == f"req_{i}_{swiat.p(pid)['run_id']}" for i, x in enumerate(z.values()))
    return pid, z


def wyslane(swiat):
    return [(d["cialo"]["request_id"], d["cialo"]["choice"]) for d in swiat.brama.dziennik if d["sciezka"].endswith("/approval")]


@pytest.mark.parametrize("restart", [False, True])
@pytest.mark.parametrize("kolejnosc", [((A, "once"), (B, "deny")), ((B, "once"), (A, "deny")),
                                       ((A, "deny"), (B, "once")), ((B, "once"), (A, "once"))])
def test_dwie_prosby_naraz_rozliczaja_sie_osobno(swiat, kolejnosc, restart):
    pid, z = naraz(swiat)
    (x, wx), (y, wy) = kolejnosc
    assert odpowiedz(swiat, pid, z[x], wx).status_code == 200
    if restart:
        swiat.restart()
    time.sleep(0.5)                                     # wynik pierwszego i stan bramy nie zdejmują drugiej prośby
    assert czekaja(swiat, pid, 1) == {y: z[y]}
    inny = "deny" if wx == "once" else "once"           # drugi klik w rozstrzygniętą nie zmienia jej ani drugiej
    assert odpowiedz(swiat, pid, z[x], inny).status_code == 409
    assert odpowiedz(swiat, pid, z[y], wy).status_code == 200
    swiat.do_stanu(pid, "gotowe")
    assert wyslane(swiat) == [(z[x]["request_id"], wx), (z[y]["request_id"], wy)]
    assert swiat.brama.wykonane == [co for co, w in kolejnosc if w == "once"]


def test_dwie_prosby_naraz_zna_po_restarcie_ze_stanu_bramy(swiat):
    pid, z = naraz(swiat)
    swiat.sil.db.zmien_przebieg(pid, zgoda=None, stan="pracuje")
    swiat.restart()
    po = czekaja(swiat, pid, 2)
    assert {k: x["request_id"] for k, x in po.items()} == {k: x["request_id"] for k, x in z.items()}
    for co, wybor in ((B, "deny"), (A, "once")):
        assert odpowiedz(swiat, pid, po[co], wybor).status_code == 200
    swiat.do_stanu(pid, "gotowe")
    assert swiat.brama.wykonane == [A]


def test_ten_sam_klik_dwa_razy_przy_dwoch_prosbach(swiat):
    """Ta sama decyzja z drugiego urządzenia to nadal jedna decyzja, a nie „czas minął”."""
    pid, z = naraz(swiat)
    assert [odpowiedz(swiat, pid, z[A], "once").status_code for _ in range(2)] == [200, 200]
    r = odpowiedz(swiat, pid, z[A], "deny")
    assert r.status_code == 409 and r.json()["blad"]["kod"] == "decyzja_przyjeta"
    assert list(czekaja(swiat, pid, 1)) == [B] and wyslane(swiat) == [(z[A]["request_id"], "once")]
    assert odpowiedz(swiat, pid, z[B], "deny").status_code == 200
    swiat.do_stanu(pid, "gotowe")
    assert swiat.brama.wykonane == [A]


def test_wygasniecie_jednej_z_dwoch_zostawia_druga(swiat):
    pid, z = naraz(swiat)
    p = swiat.p(pid)
    swiat.sil.db.zmien_przebieg(pid, zgoda={**p["zgoda"], "wygasa_at": time.time() - 1})
    assert list(czekaja(swiat, pid, 1)) == [B]
    ramki = [(t, d) for t, d in swiat.ramki("przebieg.zgoda") if d["id"] == pid]
    assert ramki[-1][1]["zgoda"]["wygasla"] and ramki[-1][1]["zgoda"]["request_id"] == z[A]["request_id"]
    r = odpowiedz(swiat, pid, z[A], "once")
    assert r.status_code == 409 and r.json()["blad"]["kod"] == "zgoda_wygasla"
    assert odpowiedz(swiat, pid, z[B], "once").status_code == 200
    assert wyslane(swiat) == [(z[B]["request_id"], "once")]


def test_stop_zdejmuje_obie_prosby(swiat):
    pid, z = naraz(swiat)
    assert swiat.k.post(f"{P}/przebiegi/{pid}/stop").status_code == 202
    assert swiat.p(pid)["zgoda"] is None
    assert [odpowiedz(swiat, pid, z[co], "once").status_code for co in (A, B)] == [409, 409]
    assert wyslane(swiat) == [] and swiat.brama.wykonane == []


# ------------------------------------------------------------------------------------- zgoda na płatność

class Prosba:
    """Rozmowa, w której agent prosi o zgodę na 5 PLN dla `SKLEP`."""

    def __init__(self, swiat):
        self.s = swiat
        out = swiat.nowy(f"@teste2ea [[zgoda-platnosc: 5 PLN | {SKLEP}]]")
        self.wid = out["watek"]["id"]
        swiat.do_stanu(out["przebiegi"][0]["id"], "gotowe")
        self.adres = f"{P}/rozmowy/{self.wid}"
        os_ = swiat.k.get(self.adres + "/os").json()["pozycje"]
        self.body = {"pozycja": next(x["id"] for x in os_ if x["rodzaj"] == "agent"), "kwota": "5 PLN", "odbiorca": SKLEP}

    def klik(self, co="zgoda"):
        return self.s.k.post(f"{self.adres}/{co}-platnosci", json=self.body)

    def rejestr(self) -> list[dict]:
        return zk()._zgody_platnosci(self.s.home)

    def wlasciciel(self) -> list[str]:
        return [w["tekst"] for w in self.s.sil.db.wpisy(self.wid) if w["rodzaj"] == "wlasciciel"][1:]

    def slady(self) -> int:
        return self.s.sil.db._conn.execute("SELECT count(*) FROM meta WHERE klucz LIKE 'klik_platnosci:%'").fetchone()[0]

    def napisz(self, tekst="Jednak nie kupuj"):
        self.s.sil.db.dodaj_wpis(self.wid, rodzaj="wlasciciel", tekst=tekst)


zk = T.trasy.zgoda_karty
ZGODA = f"Zgoda na płatność kliknięta w panelu: 5 PLN, {SKLEP}."


@pytest.fixture
def klikniecie(swiat):
    return Prosba(swiat)


def kod(r) -> tuple[int, str]:
    return r.status_code, r.json()["blad"]["kod"]


def test_zgoda_po_nieudanym_zapisie_przepada_a_drugi_klik_dziala(swiat, klikniecie, monkeypatch):
    def awaria(**_):
        raise sqlite3.OperationalError("database or disk is full")

    with monkeypatch.context() as m:
        m.setattr(swiat.sil.db, "dodaj_przebieg", awaria)
        assert kod(klikniecie.klik()) == (503, "zapis_wysylki")
    assert klikniecie.rejestr() == [] and klikniecie.wlasciciel() == [] and klikniecie.slady() == 0
    a, b = klikniecie.klik(), klikniecie.klik()
    assert a.status_code == 200 and a.json() == b.json()
    assert klikniecie.wlasciciel() == [ZGODA] and len(klikniecie.rejestr()) == 1


def test_zgoda_przepada_gdy_baza_nie_zatwierdzi_wiadomosci(swiat, klikniecie):
    """Zgoda jest już w rejestrze, a baza odrzuca całą wiadomość dopiero przy COMMIT."""
    swiat.sil.db._conn.executescript(
        "CREATE TABLE proba (id TEXT REFERENCES watki(id) DEFERRABLE INITIALLY DEFERRED);"
        "CREATE TRIGGER psuje_koniec AFTER INSERT ON przebiegi BEGIN INSERT INTO proba VALUES ('nie ma'); END;")
    assert kod(klikniecie.klik()) == (503, "zapis_wysylki")
    assert klikniecie.rejestr() == [] and klikniecie.wlasciciel() == [] and klikniecie.slady() == 0


@pytest.mark.parametrize("chwila", ["przed odczytem", "po odczycie", "przed przekazaniem"])
def test_nowa_wiadomosc_w_trakcie_klikniecia_zatrzymuje_zgode(swiat, klikniecie, monkeypatch, chwila):
    cel, nazwa = (zk(), "przygotuj_zgode_platnosci") if chwila == "przed przekazaniem" else (M.scalanie, "os_watku")
    oryginal = getattr(cel, nazwa)

    def z_wiadomoscia(*a, **kw):
        if chwila == "przed odczytem":
            klikniecie.napisz()
            return oryginal(*a, **kw)
        wynik = oryginal(*a, **kw)
        klikniecie.napisz()
        return wynik

    with monkeypatch.context() as m:
        m.setattr(cel, nazwa, z_wiadomoscia)
        r = klikniecie.klik()
    assert kod(r) == (409, "zmiana_rozmowy") and "zmieniła się rozmowa" in r.json()["blad"]["komunikat"]
    assert "conversation changed" in r.json()["blad"]["komunikat_en"]
    assert klikniecie.rejestr() == [] and klikniecie.wlasciciel() == ["Jednak nie kupuj"] and klikniecie.slady() == 0
    assert kod(klikniecie.klik()) == (409, "stara_prosba")
    swiat.restart()
    assert klikniecie.wlasciciel() == ["Jednak nie kupuj"] and not swiat.brama.runs("jarvo")


def test_odmowa_po_zerwanym_polaczeniu_wygrywa_ze_zgoda(swiat, klikniecie, monkeypatch):
    """Odmowa dociera do silnika podczas przygotowania zgody. Agent nie dostaje zlecenia zakupu nawet na chwilę."""
    oryginal, w_polowie, puszczaj = zk().przygotuj_zgode_platnosci, threading.Event(), threading.Event()

    def powoli(*a, **kw):
        w_polowie.set()
        assert puszczaj.wait(10)
        return oryginal(*a, **kw)

    monkeypatch.setattr(zk(), "przygotuj_zgode_platnosci", powoli)

    async def przebieg():
        async with httpx.AsyncClient(transport=httpx.ASGITransport(app=swiat.k.app), base_url="http://test",
                                     headers={"X-Jarvo-Request": "1"}) as k:
            zgoda = asyncio.create_task(k.post(klikniecie.adres + "/zgoda-platnosci", json=klikniecie.body))
            assert await asyncio.to_thread(w_polowie.wait, 10)
            zgoda.cancel()
            with pytest.raises(asyncio.CancelledError):
                await zgoda
            wykonaj = swiat.sil.wykonaj

            def po_wejsciu_odmowy(coro):
                async def z_sygnalem():
                    # Sygnalizuj po oddaniu pętli przez drugie żądanie, gdy już czeka na pierwsze.
                    asyncio.get_running_loop().call_soon(puszczaj.set)
                    return await coro
                return wykonaj(z_sygnalem())

            monkeypatch.setattr(swiat.sil, "wykonaj", po_wejsciu_odmowy)
            return await k.post(klikniecie.adres + "/odmowa-platnosci", json=klikniecie.body)

    r = asyncio.run(przebieg())
    assert r.status_code == 200 and r.json()["odmowa"] is True
    z, = klikniecie.rejestr()
    assert "odmowa_at" in z and zk().zgoda_platnosci(swiat.home, SKLEP) is None
    assert klikniecie.wlasciciel() == [f"Nie zgadzam się na płatność: 5 PLN, {SKLEP}."]
    assert kod(klikniecie.klik()) == (409, "rozstrzygnieta_prosba")
    T.czekaj(lambda: swiat.brama.runs("jarvo"), 10, "odmowa dotarła do agenta")
    wejscia = [p["cialo"]["input"] for p in swiat.brama.runs("jarvo")]
    assert len(wejscia) == 1 and "Nie zgadzam się" in wejscia[0] and ZGODA not in wejscia[0]


def test_blad_bazy_nie_zabiera_zgody_ktora_agent_dostal(swiat, klikniecie, monkeypatch):
    nadaj = swiat.hub.nadaj

    def bez_odczytu(*_):
        raise sqlite3.OperationalError("database is locked")

    def awaria(typ, *a, **kw):
        if typ == "watek.wpis":                                     # pierwsza czynność po zatwierdzeniu wiadomości
            m.setattr(swiat.sil.db, "wpis_po_kluczu", bez_odczytu)
            raise sqlite3.OperationalError("disk I/O error")
        return nadaj(typ, *a, **kw)

    with monkeypatch.context() as m:
        m.setattr(swiat.hub, "nadaj", awaria)
        assert kod(klikniecie.klik()) == (503, "zapis_wysylki")
    z, = klikniecie.rejestr()
    assert zk().zgoda_platnosci(swiat.home, SKLEP) == z

    with monkeypatch.context() as m:                                # ponowienie, a bazy nie da się zapytać o wpis
        m.setattr(swiat.sil.db, "wpis_po_kluczu", bez_odczytu)
        assert kod(klikniecie.klik()) == (503, "zapis_wysylki")
    assert klikniecie.rejestr() == [z]
    r = klikniecie.klik()
    assert r.status_code == 200 and r.json()["zgoda"]["id"] == z["id"] and len(r.json()["przebiegi"]) == 1
    assert klikniecie.wlasciciel() == [ZGODA]


@pytest.mark.parametrize("zmiana", ["", "nowsza wiadomość", "kosz", "archiwum", "inny adresat"])
def test_zgoda_po_awarii_panelu_idzie_do_agenta_albo_przepada(swiat, klikniecie, zmiana):
    """Panel padł, gdy zgoda była już w rejestrze, a wiadomość jeszcze niezatwierdzona."""
    adresat = "test-e2e-b" if zmiana == "inny adresat" else "jarvo"
    db, zrodlo = swiat.sil.db, f"{klikniecie.wid}:{klikniecie.body['pozycja']}"
    slad = T.trasy._slad_klikniecia(zrodlo, adresat, "5 PLN", SKLEP)
    db.ustaw_meta(slad, db.koniec_watku(klikniecie.wid))
    z = zk().zapisz_zgode_platnosci(swiat.home, "5 PLN", SKLEP, zrodlo=zrodlo, adresat=adresat)
    if zmiana == "nowsza wiadomość":
        klikniecie.napisz()
    elif zmiana == "kosz":
        db.usun(klikniecie.wid)
    elif zmiana == "archiwum":
        db.zmien(klikniecie.wid, archiwum=True)
    swiat.restart()
    assert klikniecie.rejestr() == ([] if zmiana else [z]) and klikniecie.slady() == 0
    assert klikniecie.wlasciciel().count(ZGODA) == (0 if zmiana else 1)

    def prace():                    # restart w trakcie wysyłki powtarza żądanie z tym samym kluczem: to wciąż jedna praca
        return [p for p in swiat.brama.przebiegi.values() if p.agent == "jarvo"]

    if not zmiana:
        T.czekaj(prace, 10, "agent dostał zgodę")
        swiat.restart()
        time.sleep(0.3)
    assert len(prace()) == (0 if zmiana else 1)


def test_odzyskanie_pomija_usuwana_probe_i_obsluguje_nastepna_rozmowe(swiat, klikniecie):
    db = swiat.sil.db
    proba = db.utworz_watek(probna=True)["id"]
    db.ustaw_meta(M.rozmowy.proba.META + proba, "1")
    for wid, sklep in ((proba, "test.test"), (klikniecie.wid, SKLEP)):
        zrodlo = f"{wid}:m_1"
        db.ustaw_meta(T.trasy._slad_klikniecia(zrodlo, "jarvo", "5 PLN", sklep), db.koniec_watku(wid))
        zk().zapisz_zgode_platnosci(swiat.home, "5 PLN", sklep, zrodlo=zrodlo, adresat="jarvo")

    async def odzyskaj():
        await swiat.sil.wykonaj_fn(T.trasy.odzyskaj_zgody, swiat.sil)

    asyncio.run(odzyskaj())
    assert klikniecie.slady() == 0
    assert zk().zgoda_platnosci(swiat.home, "test.test") is None
    assert db.wpisy(proba) == []
    assert klikniecie.wlasciciel() == [ZGODA]


def test_wycofanie_zostawia_uzyta_i_cudza_zgode(tmp_path):
    a, b = (zk().zapisz_zgode_platnosci(tmp_path, "5 PLN", f"{n}.test", zrodlo=f"w:{n}") for n in "ab")
    assert zk().zuzyj_zgode_platnosci(tmp_path, a["id"])
    zk().wycofaj_zgode_platnosci(tmp_path, a["id"])
    zk().wycofaj_zgode_platnosci(tmp_path, "zp_nieznana")
    assert [z["id"] for z in zk()._zgody_platnosci(tmp_path)] == [a["id"], b["id"]]
    zk().wycofaj_zgode_platnosci(tmp_path, b["id"])
    assert [z["id"] for z in zk()._zgody_platnosci(tmp_path)] == [a["id"]]


@pytest.mark.parametrize("sklep,odrzucona", [("sklep.test", True), ("test.sklep.test", False), ("inny.test", False)])
def test_przygotowana_zgoda_nie_wchodzi_po_nowszej_odmowie_sklepu(tmp_path, sklep, odrzucona):
    z, nowa = zk().przygotuj_zgode_platnosci(tmp_path, "5 PLN", "sklep.test", zrodlo="w:1", teraz=1000)
    assert nowa and zk()._zgody_platnosci(tmp_path) == []
    zk().zapisz_zgode_platnosci(tmp_path, "5 PLN", sklep, zrodlo="w:2", teraz=1001, odmowa=True)
    if odrzucona:
        with pytest.raises(zk().NieaktualnaProsba):
            zk().dopisz_zgode_platnosci(tmp_path, z)
    else:
        zk().dopisz_zgode_platnosci(tmp_path, z)
    assert (zk().zgoda_ze_zrodla(tmp_path, "w:1") is None) is odrzucona


# ------------------------------------------------------------------------------------- karta w przeglądarce

@pytest.mark.skipif(shutil.which("node") is None, reason="node")
def test_karta_platnosci_czyta_kwote_i_odbiorce():
    r = subprocess.run(["node", str(Path(__file__).with_name("js") / "zgody.test.cjs")], capture_output=True, text=True,
                       timeout=60)
    assert r.returncode == 0, r.stdout + r.stderr
